# Arrays: closing the gap with Mindcode, and going past it

A companion to `research/OPTIMIZER-RESEARCH.md` and `research/MINDCODE-TECHNIQUES.md`. The question: Mindcode's arrays are much bigger than Mist's. Why, and what can Mist do about it?

Everything below was measured. Mindcode's side is the output of Mindcode 3.21.5 for the sieve program `test.txt` (not kept in the repo), run on Mist's MLOG emulator. Mist's side is the same program ported to Mist (`mc48.mist`), plus probes and hand-written MLOG for strategies Mist doesn't have yet.

To run Mindcode's output, the harness adds `select`, text dispatch (`read @counter "…" i`) and `format` to the emulator. To model build 160, it also lets memory keep objects.

Every printed result was checked: 1,548,136 for the sum of primes up to 5000, and 669 primes. The harness and programs are in `research/array-gap/` (untracked). Nothing in `src/` changed.

---

## 1. The gap in numbers

The program sums the primes up to 5000 with a bit-packed sieve: 48 bits per array element, one bit per odd number. Mindcode keeps the array in processor variables, with no memory block.

| Version | Lines | Executed | Array capacity |
|---|---:|---:|---|
| Mindcode, `var data[512]` | 732 | 52,750 | 512 elements (VALUE ≤ 49,150) |
| Mist today, `[0; 53]` | 474 | **238,770** | 262 elements at most |
| Mist, only `test_and_set` inlined (F1 avoided, `get_bit` still a call) | 151 | 56,092 | 262 |
| Mist, `get_bit` and `set_bit` inlined | 153 | 52,178 | 262 |
| Mist, every function `inline` | 157 | 46,024 | 262 |

There are two separate gaps.

1. **Speed, which is a bug.** Mist copies the whole array on every call (F1). Without the copy, Mist is within 6% of Mindcode's speed (56,092 against 52,750) at a fifth of the size, and faster once the helpers are inlined. Each Mist access is cheaper:
   - Mist: `lookup`, `sensor`, `read`, which is 3 instructions.
   - Mindcode, shared table: `set` return, `set` index, `read @counter`, `select`, `set @counter`, `read`, which is 6.
2. **Capacity, which is real.** Mist's in-processor arrays stop at 262 elements (the `block` content category). Memory arrays stop at one block (512). Mindcode's in-processor array reaches 512 and more, at about 0.67 lines per element. Its memory arrays can also span several blocks. The user's edit to `examples/8_primes.mist` (`[false; 2500]`) fails with five banks given, because "2500 elements don't fit a memory block", although the banks hold 2,560 between them.

Mindcode's 732 lines are mostly the cost of its capacity:

| Part | Lines |
|---|---:|
| Code | 133 |
| Name table: 256 branches of `select` and `set @counter` | 512 |
| `draw triangle` declarations | 86 |

With `var data[53]` it would be about 170 lines (an estimate: Mindcode couldn't be built here, with no `javac` and no Maven cache).

---

## 2. How Mindcode gets its capacity

| Kind | How an element is reached | Capacity | Mist has it? |
|---|---|---|---|
| **Compact table** (`var a[N]`, target 8) | A `@counter` table maps the index to the element's **name**, then `read`/`write @this name`. It is folded: one `select` serves elements `k` and `k + N/2`. | Instruction budget: about 1 line per element plus ⅙ for declarations, so 600–700 | No |
| **Regular table** | A table branch per element, reading or writing the variable directly. Inlined, with instruction injection. | Budget: 2 lines per element per table | No |
| **Lookup array** | `lookup` + `sensor @name`, like Mist's keyed storage | block 260, unit 56, item 20, liquid 11, **team 7** | Yes, but no `team` |
| **External array** | `read`/`write` on a memory block, at an offset | One block | Yes |
| **Large array** | Several memory blocks: the block is found by an internal table | Any number of blocks | **No** |
| **Remote array** | Variables of another processor, `read v processor1 "name"`. The `bigarray` library builds storage processors of 4,096 named variables. | Unbounded | No |
| **Short array** (2–4 elements) | `select` chains or `if`s, with no table and no declarations | n/a | No |

---

## 3. What Mist gets wrong today (measured)

These are fixes, not new strategies. Ranked by effect.

### F1. A parameter that only ever gets one array still copies it (M2)

In the port, `data` reaches `get_bit` two ways: directly from `sum_primes`, and through `test_and_set`'s parameter.

**Cause.** `_rewrite_calls` (`src/mist/storage/select.py` 198–222) collects, for each parameter, the set of `Array` objects passed to it. It shares the layout only when `len(arrays - {param}) <= 1`. Inside `test_and_set`, `data` is that function's own parameter, a different `Array` from the caller's `data`. So `get_bit`'s parameter "receives two arrays", gets storage of its own in another category, and every call copies all 53 elements in (106 instructions; `mc48.mlog` lines 65–171).

**Fix.** Resolve arguments to their group before counting. Union the parameters that are shared, repeat until nothing changes, and compare `find(a)` roots instead of `Array` objects. One root means one shared layout, however many functions the array passes through. Copy-in/copy-out stays for real aliasing of different arrays.

**Effect.** Measured on this program with only `test_and_set` inlined, so that `get_bit` receives just one array and stays a real call: 474 → 151 lines and 238,770 → 56,092 executed. Any program that passes an array down two levels gains the same way.

### F2. Arrays are initialized one `write` per element

- `primes999` (500 elements): 500 of 543 lines are `write 0 bank1 k`.
- The port: 53 lines of `write 0 @this …`.
- A 262-element keyed array would spend 262 lines.

This, not storage, is why a large array can't fit even when storage exists.

**Fix** (MINDCODE-TECHNIQUES A15): initialize by a loop when the array is long enough. A memory loop is 4 lines. A keyed loop is 6 (`lookup`, `sensor`, `write`, `add`, `jump`, and the counter's `set`). It runs about 3 to 5 instructions per element, once per run.

Measured on the 500-element sieve:

| | Lines | Executed |
|---|---:|---:|
| Hand-written with a loop | 41 | 7,571 |
| Mist today | 543 | 7,976 |

The loop is **faster** too, since Mist's version also keeps bounds checks and truncations (F3, F4).

### F3. Indices truncated when they need no truncation

- `op or _v0 _v0 0` follows `op floor`, `op idiv` or `op ceil`. These always give an integer (or `null`, which the bounds check already stopped).
- When the index goes straight into `lookup`, `read` or `write`, all three truncate it themselves (`numi()`; `LExecutor` ReadI, `GlobalVars.lookupContent`, `MemoryBlock.read`).
- STORAGE M3 truncates "before it is combined with anything". With `k = 1, j = 0` and no base offset, nothing is combined.
- Seen in a1–a8, `mc48`, and `primes999` (two per access).

**Fix:**
- give integer ranges to the results of `floor`, `ceil`, `idiv` and `round` in `ranges.py`, whatever the input;
- skip the `or` when the index's only use is an instruction that truncates.

### F4. The same bounds check repeated

In a3, `jump … lessThanEq _v0 -1; jump … greaterThanEq _v0 5` appears three times for the same `_v0` and the same `N`. In a4 it appears six times. A `check i, N` dominated by an identical `check` is redundant.

**Fix.** Value-number `check` as an effect that can be removed when an identical, dominating check exists. With A7 (`@time ≥ 0`) every check in a1–a8 is provable anyway.

### F5. Memory takes only numbers, but build 160 keeps anything

`MemoryBlock.java` 91–123 (build 160) stores `objval` when the value is an object, and gives it back on `read`. That includes `null`, strings, units and buildings. STORAGE §8.4 is therefore answered for build 160, and so is the "numbers only" rule (M4).

- Today `--memory cell1` is ignored for a3: its values can't be proven non-`null`. Arrays of strings (a6) never go to memory.
- With the A10 build guard, `--memory-keeps-null` becomes the default for build 160, and memory takes every element type.

### F6. Constant arrays are rebuilt every run

a1, a6 and a8 write their constant values after the `_decl` guard. Those `write`s run on every run, though processor variables keep their values between runs.

**Fix:** move the initialization of a *constant* keyed array inside the guard. This saves N executed per run. For integer constants, C6 below is better still.

### F7. Smaller things the probes showed

- A `bool` used twice is materialized (`op equal`, then `jump … notEqual _v2 1`) where each use could test the source condition directly (`mc48ii`, lines 103–104 and 108).
- The re-test of `fresh` after the inner loop is on a path where it is known to be true: branch threading (OPTIMIZER-RESEARCH §4.2).
- A syntax error prints a Python traceback instead of a message (`MistSyntaxError` isn't caught in `main`).
- There is no `rand` built-in. MLOG has `op rand`.

**Status:** all four fixed. A branch on a stored comparison now tests the comparison (peephole). A condition already settled is not re-tested (branch threading in `simplify_cfg`, and in code generation where the IR must keep the block). Syntax errors print `mist: line:col: message`. `rand(x)` lowers to `op rand` as a `reads` operation, so it is never merged or hoisted; `floor(rand(n))` is in `0..n-1`, so indexing with it needs no bounds check. Measured: `mc48ii` went from 153 lines and 44,358 executed to 151 and 44,334; `mc48` is unchanged (145 / 58,543).

---

## 4. Capacity: new strategies, measured

The test case is `8_primes.mist`, at limit 5000 with 2,500 entries. Mist rejects it today. Every variant below gives 669 primes and a sum of 1,548,136.

| Strategy | Storage | Lines | Executed | Status |
|---|---|---:|---:|---|
| C1a: span 5 banks, block table in a cell | bank1–5, cell1 | 59 | **51,870** | build 160 (object memory) |
| C1b: span 5 banks, `@counter` dispatch | bank1–5 | 81 | 61,524 (≈ 56,200 with text dispatch) | any build |
| C2a: bit-packed, 53 per word | **one cell** (48 of 64 words) | 54 | 56,552 | any build |
| C2b: bit-packed, keyed | **no memory**: 48 processor variables | 70 | 67,308 | any build |

### C1. Arrays spanning memory blocks

This is Mindcode's large array, and the case that motivated this study. Banks hold 512 = 2⁹, so the index splits without division: `op shr hi i 9` and `op and lo i 511`.

**C1a.** Write the block references into a table once per run: `write bank1 cell1 0` and so on. Build 160 memory keeps objects (F5). An access is then:

```mlog
op shr hi i 9
read blk cell1 hi
op and lo i 511
read x blk lo
```

That is 4 instructions on every path and no table code. The table can live in the last bank's spare slots instead of a separate cell: 2,560 − 2,500 leaves 60 free. That costs one `op add` per access.

**C1b.** Without object memory, dispatch on `hi`: `read @counter "…" hi` with one `read x bankK lo; jump` branch per block. That is 5 instructions and 2k lines per access site.

Initialization writes every block at the same offset in one loop: 7 lines, 512 iterations.

**Sequential loops** can keep the block in a variable for a whole run of 512 indices. This is loop splitting by block, Mindcode's list-iteration loops done by the optimizer. Accesses then cost what a single-block array costs.

### C2. Bit-packing `bool` and small-enum arrays

**Domain.** An array of `bool`, or of an enum with `v` variants, stores `⌊53 / ⌈log₂ v⌉⌋` elements per word.

- 53 bits is the most a double holds exactly.
- `shl`, `shr`, `and` and `or` cast to `long` and back (`LogicOp.java` 26–28), which is exact below 2⁵³.
- Mindcode's example uses 48 by hand.

**Costs:**

| Operation | Instructions |
|---|---|
| Read | `idiv`, `read`, `mod`, `shr`, `and` (5), plus `lookup` and `sensor` when keyed |
| Set to a constant | `read`, `shl`, `or`, `write`, plus the index split |
| Store a general value | 2 more (clear the bit, then set it) |
| Initialize `[false; N]` | ⌈N/53⌉ words of 0 |
| Initialize `[true; N]` | 2⁵³ − 1 per word |

**Measured cost.** On the 500-entry sieve, packing runs 10,442 executed against 7,571 for the unpacked loop version (+38%). Its storage is 53× smaller.

**Iterating.** A loop that walks the array in order can read each word once and shift: `op and b w 1; op shr w w 1`. Per element that saves `idiv`, `mod` and `read`, which removes most of the gap.

**Where it lets Mist beat Mindcode.** Mindcode makes the programmer write the packing (that program's `setBit` and `getBit`). Mist knows the element type, so it can pack `[bool; N]` on its own, and the source stays `composite[i] = true`. The `8_primes` example then compiles unchanged with no memory blocks at all (C2b), in 70 lines. Mindcode needs 732 lines for its hand-packed version, though most of those buy capacity this sieve doesn't use (§1).

**Ordering against M6.** Packing has fewer lines than spanning but is slower. Under M6 (size first) it would win whenever both fit, which is not always what a user wants. See decision D1.

### C3. More keyed capacity: team, and spanning categories

- **Team** adds a category of 7 (`GlobalVars.lookableContent`; MINDCODE-TECHNIQUES A9).
- **Spanning categories.** One array can span categories: indices 0–261 use `block`, 262–317 use `unit`, and so on. That gives 356 elements in one array, at 1–2 extra instructions per access for the range branch.
- **With C2 combined**, that is 356 × 53 = 18,868 bits in processor variables alone. That covers a sieve to about 37,700, with no table and no memory.

### C4. Compact name tables (Mindcode's internal arrays)

These are for arrays that are larger than any category, or that hold non-numbers when memory isn't available.

- Each table branch gives the element's *name*.
- With `select` folding, a branch serves two elements, so the table is about 1 line per element, plus ⅙ line of declaration.
- Mist's names are its own (`_a3_17`), so no content table is needed.

**Better than Mindcode: a hybrid.** Elements 0–261 stay keyed, with no table at all, and only the rest go through a table. A 512-element array then costs about 125 table lines plus 42 declarations, against Mindcode's 512 plus 86. The price is one comparison per access.

### C5. Remote storage processors (later)

Mindcode's `bigarray` uses whole processors as storage. One processor's variables, `block`-keyed, hold the *names* of 4,096 variables, which a second-level `read v proc "name"` reaches. The capacity is unbounded. It needs a multi-processor build and a setup program, which goes beyond Mist's one-program model, so it is listed for completeness.

### C6. Constant integer arrays as one string

This is not in Mindcode, whose constant arrays use regular tables.

`read x "<\uXXXX…>" i` returns the character code at `i` (`LExecutor` ReadI: `str.charAt(address)`, `NaN` → `null` when out of range). A constant array of integers 0–65535, with an offset for any other window of 65,536 values, becomes **one instruction, with no table, no declarations and no initialization**.

- a8, 20 small integers: 32 lines → about 7.
- **Encoding.** Every character can be written: `LAssembler.unescape` decodes `\uXXXX`, `\n`, `\"` and `\\`.
- **Limit.** `LParser` limits a literal to 65,535 UTF-8 bytes: 1 byte below `0x80`, 2 below `0x800`, otherwise 3. That is at least 21,845 elements.
- **Values that aren't integers** fit when an exact affine map `v = a·c + b` exists. Check it at compile time in IEEE doubles. It costs 1–2 `op`s.
- The emulator doesn't model `read` on a string yet. It needs that before this can be tested.

---

## 5. Speed: where tables beat keyed access

Mindcode's tables are also its *fast* path. A per-site, inlined table with text dispatch costs 3 executed: `read @counter`, the branch, `jump`. Mist's keyed access costs 3 to 4 plus the key.

| Technique | What it does | Measured or estimated |
|---|---|---|
| Short arrays (N ≤ 4) by `select` or `if` | Read 1–3 instructions, write 2–4. Frees a content category and its declarations. | a7 (N = 3): keyed takes 4 per access plus 3 declarations and 3 initializations |
| Instruction injection (MINDCODE-TECHNIQUES A13) | Read-modify-write inside each branch: `a[p] += x` takes 3 executed | a2: 5 today |
| **Index specialization** (Mist's own) | For a region where every access uses the same index `p < N`, dispatch on `p` once and give each branch the whole region with constant indices. All six arrays of a4 become scalars, with no keys and no declarations. | a4: about 8 executed per pass against about 42 today; size N × region |

Index specialization generalizes injection from one instruction to a region. It is a speed trade, so it belongs in the budgeted mode (MINDCODE-TECHNIQUES B.1: apply, measure, keep it if it pays).

---

## 6. Decisions for you

| # | Decision | Recommendation |
|---|---|---|
| D1 | Should packing (C2) compete under M6? Packing has fewer lines than spanning (C1), so under M6's size-first rule it would always win, but it runs about 10–40% slower. | Keep packing out of M6's comparison. Use it only as a capacity fallback, when no unpacked strategy fits, or when the user asks for it. Arrays that fit today keep their speed. |
| D2 | Make build 160 the target: object memory, `null` kept, `select`, text dispatch, guarded by A10. | Yes. It unlocks C1a, F5, short arrays by `select`, and text-dispatch tables. |
| D3 | Allow table-based arrays (C4), whose code grows with N? | Yes, as a capacity fallback after keyed, packed and memory storage. Use the hybrid layout. |

**Decided (2026-12-09):**

- **D1:** packing is a capacity fallback only, used when no unpacked strategy fits, and it stays out of M6's size-first comparison. Users can also opt in to it explicitly.
  - **Revised:** M6 now compares executed instructions first, weighted by loop trips, and packing is a candidate like the others (STORAGE.md M6, §5.5). It wins where initialization outweighs the accesses; access-heavy arrays stay unpacked. `--pack` still forces it, and `--prefer-size` ranks by size first. Measurements: `research/storage-choice/FINDINGS.md`.
- **D2:** yes. Build 160 is the target, guarded by A10.
- **D3:** yes, as a capacity fallback after keyed, packed and memory storage, with the hybrid layout.

**Built since:** build 160 memory is the default, with the G9 guard for spanned arrays (D2). Arrays span memory blocks through a table (C1a, STORAGE.md §5.4). `bool` arrays are packed as a fallback, or with `--pack` (C2, D1; STORAGE.md §5.5); enums aren't packed yet. The user's 2,500-entry sieve compiles over 5 banks (82 lines, 55,777 executed), packed with no memory (121 lines, 64,610), or packed into one bank (105 lines, 53,940). Tables (C4, D3) are built as hybrid `@counter` tables (STORAGE.md §5.7): by default the fallback for non-`bool` arrays of 263 to 800 elements that nothing else holds, and with `--tables` a candidate of the cost model. Not built yet: team and spanned categories (C3), string tables (C6).

## 7. Suggested order

1. **F1** (one root per array parameter): the 4.5× slowdown. Then **F2** (initialization by loop), **F3** and **F4**. All are local, and each was measured above.
2. **F5**: build 160 memory takes anything (needs D2 and A10).
3. **C1**: spanning blocks. This makes `[false; 2500]` compile with `--memory bank1 … bank5`.
4. **C2**: automatic bit-packing of `bool` and enum arrays. The same program then needs no memory.
5. **C6** (string tables), then **C3** (team, spanning categories).
6. **C4** (hybrid tables) and §5 (short arrays, injection, specialization) under the budgeted mode.
