# Mist — Storage Model

This document specifies storage selection (DOCS.md §5 and §8.3): where each array lives in MLOG, how an element access becomes MLOG operands, and how IR values get MLOG variable names. It runs after optimization (OPTIMIZE.md) and before the calls that are left are planned (CALLS.md) and code is generated (CODEGEN.md).

Each design choice is a numbered **Decision M*n***, which the code cites. §9 lists them. §8 collects the facts about MLOG that they depend on, each with a test program and what the game did.

---

## 1. Where storage selection runs

The IR keeps arrays abstract (IR.md I4): an `elem` selects an element, and `load` and `store` use it. Storage selection makes three choices for each array, then rewrites the IR so that no `elem` is left:

1. **Merge arrays** that are only copies of each other (§2).
2. **Group arrays** that must share a layout because they are passed to the same parameter (§3).
3. **Choose a strategy** for each group, by cost (§6), and lay its elements out: separate variables, a memory block at an offset, or dynamically keyed variables (§4, §5).

A short optimization round runs afterwards, so the index arithmetic the rewrite adds is folded, shared and cleaned up like any other code. As built, that round **leaves out load and store elimination** (OPTIMIZE.md O5): it reasons about one function's arrays at a time, and after selection an array's storage is static and may be shared with other functions (§3). Its dead-array rule would remove a copy into a callee's parameter, which the caller never reads itself.

An array whose elements are never read or written, only bounds-checked (optimization can leave an `elem` behind for its check, OPTIMIZE.md O5), gets **no storage**: its `elem`s become `check`s and nothing else.

Structs need nothing here: lowering already splits a struct into one value per field (IR.md I3) and an array of structs into one array per field (I4). That is DOCS §7.3's "one variable per field".

---

## 2. Array moves

`let b = a;`, an array returned from a call, and `g[i] = [5, 6]` all lower to a `copy_array` (IR.md §4.3). In every strategy a copy costs a read and a write per element, so it has to go before strategies are compared.

**Decision M1: merge an array into the one it is copied to when nothing can tell them apart.**

- **Whole arrays.** `copy_array dst[], src[]` is removed, and `dst` replaced by `src` everywhere in the function, when: `dst` isn't a parameter and nothing reaches `dst` before the copy (every access of `dst` is after it, on every path); `src` isn't a parameter; and nothing reaches `src` after the copy. This is IR.md §4.3's promise for moves.
- **Into a sub-array.** `copy_array dst[i…], src[]` for a temporary `src` built just before it, as in `g[i] = [5, 6]`, is removed when `src` is only used in the copy's block, before the copy, and nothing between the first use of `src` and the copy touches `dst`. Each `elem src[j…]` becomes `elem dst[i…, j…]`.

A `copy_array` that stays is expanded by code generation into a read and a write per element.

---

## 3. Arrays across calls

A function's array parameter is a different array object from the caller's argument (IR.md I6). An array is passed by reference, so the callee must work on the argument's storage, or on a copy that is copied back.

**Decision M2: arrays connected through a parameter share a layout when they can; otherwise the call copies in and out.**

- A parameter that only ever receives **one** array, at every call site, takes that array's layout. The callee then reads and writes the caller's storage directly. This is the common case. Arguments are compared by the layout group they belong to, not as IR arrays: a function that passes its own array parameter on passes the caller's array once that parameter shares the caller's layout. So an array reaching a function both directly and through another function's parameter is still one array, and isn't copied. Sharing one parameter can let another share, so this repeats until nothing changes.
- A parameter that receives **several** arrays gets storage of its own. Each call copies the argument in before the call, and copies it back after the call only if the callee's summary says it may write that parameter (OPTIMIZE.md O6). This is DOCS §7.3's copy-in/copy-out for arrays.
- **Returned arrays** go through one **result array** per array result of the function, with its own storage. `return a` copies `a` into the result array, unless `a` is the only array the function ever returns, in which case `a` itself is the result array. The caller copies the result array into its destination, which M1 then usually merges away.
- An array local to a **recursive** function (one on a call-graph cycle) gets static storage like any other; call planning saves it on the stack around each re-entering call it outlives (CALLS.md §6).

**Decision M11: an array that recursion passes goes through a storage that is only in use at the call.** Every array has one storage, so a parameter that shares its argument's would lose its elements when its function is entered again with another array. Within a cycle of the call graph a parameter keeps to M2 where that can't happen: passed on in place, as `sort(a, lo, mid)` does, it shares and costs nothing. Otherwise it gets a storage of its own:

- **When.** It receives several arrays; or it receives a local array of a function of the cycle, and the parameter or that array is used after a call that enters its function again.
- **At a call** the caller copies the argument into it right before, and back right after if the callee may write it and the argument is still used.
- **In the function** an array of its own takes its place, copied from it at the entry and back to it before each `return` if the caller reads it. This is a local array like any other, so call planning saves it. A parameter that isn't used after the function is entered again, nor passed on as another parameter, needs none.
- **A result** is returned the same way, through a result array apart from the array returned, if the function still needs that one after it is entered again.
- **What call planning saves** (CALLS.md §6) never includes these storages: between calls nothing is in them.

Storage is static: an array local to a non-recursive function keeps its storage between calls, like the function's static frame (DOCS §7.3). This is safe because definite assignment (SEMANTICS S10) means every element is written before it is read.

---

## 4. Element access after selection

**Decision M3: `elem` is replaced by one of four instructions**, or, for a constant string (§5.8), by the value it selects.

| Instruction                  | Meaning                                                            |
|------------------------------|--------------------------------------------------------------------|
| `check i, N`                 | Stop the program unless `0 ≤ trunc(i) < N` (IR.md §4.2); one side of it may be left out (OPTIMIZE.md O20) |
| `e = slot a, k`              | Element `k` of a scalarized array: its own variable                |
| `e = address cell1, o`       | Number `o` of memory block `cell1`                                 |
| `e = key s`                  | The processor variable named by the string `s`                     |

`load e` and `store e, v` stay as they are; code generation emits `set`, `read` or `write` from what defines `e`.

- **Bounds checks.** A checked `elem` (one range analysis didn't prove, OPTIMIZE.md O10) is preceded by a `check` per index. Code generation emits each as two `jump`s around a `stop`.
- **Truncation.** Each index is truncated toward zero before it is combined with anything: `op or i 0` truncates exactly like the index of `read`, `write` and `lookup` (OPTIMIZE.md §2: bitwise operands are truncated toward zero). It is left out when range analysis shows the index is an integer (`floor`, `ceil`, `idiv`, and `mod` of integers give integers), and for a one-dimensional index that goes into `read`, `write` or `lookup` with nothing added or multiplied (a memory array at base 0, a keyed array at base 0): those truncate their operand themselves (`numi()`), exactly as `or i 0` would. With anything added, truncating first matters: `trunc(-0.5) + 5` is 5, but `trunc(4.5)` is 4. `idiv` and floor are not used: they differ from truncation on `(-1, 0)`, which passes the bounds check.
- **Linearizing.** A multi-dimensional index becomes `i·M + j` (IR.md I4), with truncated indices.
- **Constant indices** fold completely: `slot a, 3`, `address cell1, 7`, `key "lead"`.
- **A constant index out of range** can reach storage selection after inlining (CALLS.md C2), although the checker rejects one in the source. Its `check` always stops the program, so the rest of the block is cut off there and ends in `unreachable`.

The verifier rejects an `elem` after storage selection.

---

## 5. Strategies

### 5.1 Scalarized variables

Each element is a processor variable of its own (DOCS §5.2). It is only possible when every index of every access to the array is a constant after optimization, and every `copy_array` on it has constant indices. Accesses then cost nothing beyond the `set` or the use of the variable itself.

### 5.2 Memory blocks

**Decision M4: memory blocks are named by a compiler option, and arrays are packed into them.**

- Memory block names (`cell1`, `bank1`) depend on how the processor is linked in the world, so the blocks are given as an option, as for the stack (DOCS §7.3): `--memory cell1 bank1`. The capacity follows from the name: a name starting with `cell` holds 64 numbers and one starting with `bank` holds 512 (DOCS §5.4).
- Arrays are packed one after another, each at a **base offset**. Element `i` of an array at base `b` is at `b + i`; for a constant `i` that folds to one number.
- Memory keeps `null` and every other value (§8.4), so arrays of any element type can go there. `bool` is stored as 1 or 0 and an enum as its variant index, as code generation encodes them anyway (IR.md I2).

### 5.3 Dynamically keyed variables

**Decision M5: keyed arrays use content names from a table of the game.**

- **Content table.** For each `lookup` category (`item`, `liquid`, `block`, `unit`), a table lists the content names in `lookup` order. It is a data file, `crates/mist/content/v8.txt`, for the one version of the game that Mist targets: v8, build 160 or later.
- **Keys.** Element `i` of an array is the content at index `b + i` of its category, where `b` is the array's base: arrays that share a category take one part of it each, one after another (DOCS §5.5, "Sharing a category between arrays"). For a constant index the key is the content's name as a string constant. For a run-time index, it is:

  ```text
  c = lookup item, b + trunc(i)        ; mindustry lookup, effect pure
  s = sensor c, @name                  ; mindustry sensor, effect pure
  e = key s
  ```

  Both operations are `pure`, so global value numbering computes a key once, and dynamic-key reuse (OPTIMIZE.md §4.3) carries over to them.
- **Content as the index.** An index that is an item or a liquid (SEMANTICS.md S49) is `sensor i @id`. Where the array is at base 0 of that very category, `lookup` of it gives the same content back, so `s` is the `@name` of the index itself: `stock[item]` is one `sensor` and one `read`. Such an array prefers its index's category. Blocks and unit types keep the `lookup`, as those that it doesn't know share the id 0.
- **Base.** The array at base 0 pays nothing: `lookup` truncates the index itself (M3). That place goes to the array selected most often at run-time indices, by weight (M6). For another array the content index is either `op add` of the base, or one `read` of a constant string that holds the indices `b` to `b + N - 1` (research/MINDCODE-TECHNIQUES.md A16):

  ```text
  read v "<b> <b+1> …" i             ; truncates i, and gives null out of bounds
  jump <stop> strictEqual v null     ; in place of two jumps (§5.8)
  lookup item c v
  ```

  The string is used when the index isn't a proven integer, which an `add` would have to truncate first, or when its bounds aren't proven. The `add` is used for an integer proven in bounds, where both take one step but the `add` folds with the index's own arithmetic, and for an array of several dimensions.
- **Capacity.** Arrays fit a category of `C` entries when their sizes add up to at most `C`.
- **Assigning categories.** Keyed arrays are placed largest first, each in the category with room where it adds the fewest steps: none in an unused one, the largest first; in a shared one, the run-time accesses of whichever array then loses base 0. So arrays share only when the categories that could hold them alone run out. Beside a keyed stack, an array takes the *smallest* unused category that holds it, which leaves the largest to the stack (CALLS.md C6).
- **Declarations.** Every name an array can reach is declared, six per `draw triangle` (DOCS §5.5). Code generation places the declarations **after the program's last instruction**, where they never run, since that declares them (§8.3, CODEGEN.md G7). With `--declare-first` they run once at the start of the program instead; a triangle whose corners are all `null` reads as `(0, 0)` three times and has no area, but it takes a place in the draw buffer, so the cost model counts it. A name another line already names, or that fits an operand a line leaves unused, needs no triangle (CODEGEN.md G16).
- **Constant arrays.** A keyed array that only its initialization writes (stores of constants to constant keys in the program's entry block, and no other store, copy or stack restore into it) is initialized in that first-run block too: processor variables keep their values from run to run, so later runs skip those writes. Memory arrays aren't: a memory block outlives the program, and other processors can write it.
- **Constant keys.** An element at a constant index is the variable its key names, so it needs no `read` or `write`: `print graphite-press` (research/MINDCODE-TECHNIQUES.md A5). An access by a run-time key may reach it too, so the line rewrites of CODEGEN.md §6.1 treat it as they do an exposed variable: read in place, or written directly, only by the very next line. A run-time key that the MLOG rewrites find constant, as in a loop's first passes copied by tail duplication, folds to the same variable, from this table (CODEGEN.md G10, "Constants"). A table's elements (§5.7), whose names start with `_`, keep their `read` and `write`: the rewrites take such names as their own.
- **Names.** A content name is used as a processor variable name exactly as `sensor @name` gives it, dashes included (`phase-fabric`), if §8.2 confirms it works as a key.

Keyed arrays can hold any value: numbers, `null`, strings, units and buildings.

### 5.4 Spanning memory blocks

An array larger than any one memory block can span several (research/ARRAY-GAP.md C1a). It takes whole blocks of the largest size given, `k = ⌈N / C⌉` of them for `N` elements and `C` numbers a block: element `i` is number `i & (C − 1)` of block `i >> log₂ C`. The blocks themselves are values in build 160's memory, so a **table** of `k` entries holds them: one `read` finds the block at run time. The table goes at the head of an unused block, the smallest, where its base is 0 and the read needs no `add`. If that would cost an array something (the layout fails, an array goes from memory to keyed, or a memory array shares the table's block, off base 0 and paying an `add` an access), it goes in the room the data leaves in its last block, or in any other block's.

```text
part = shr i, 9                ; for banks of 512
blk  = bank part               ; read blk <table> part, + <base> unless 0
off  = and i, 511
e    = address blk, off
```

`shr` and `and` cast to a long, truncating `i` as `read` and `write` would (M3). `bank` reads a table nothing writes after the first run, so it is pure: GVN shares it between a load and a store of the same element, and loop-invariant code motion can hoist it. A constant index folds to a plain `address` of the right block. Code generation writes the table on the first run, in the first-run block (CODEGEN.md G9). A whole-array copy goes element by element, finding each element's block.

A spanned access costs three or four instructions more than memory, against two more for keyed storage, so the cost model only picks it when the array fits no single block and isn't keyed.

### 5.5 Packed `bool` arrays

A `bool` array can be packed 53 to a number (research/ARRAY-GAP.md C2): below 2⁵³ a double holds every integer exactly, and `shl`, `shr`, `and`, `or` and `not` work on longs (`LogicOp`). The packed array gets an array of `⌈N / 53⌉` **words**, which storage selection places like any number array: scalarized, in memory, keyed or spanned. Each access becomes word accesses, after the bounds check on the original index:

```text
word = idiv i, 53              bit = mod i, 53
w    = load <word>
read:  b = and (shr w, bit), 1
store: store <word>, or (w, shl 1, bit)                         ; true
       store <word>, and (w, not (shl 1, bit))                  ; false
       store <word>, or (and (w, not (shl 1, bit)), shl v, bit) ; any v
```

The `and` gives 1 or 0, which is the `bool` itself (CODEGEN.md G2). A read at a constant index that only a branch tests becomes `and w, 2^bit` tested against 0, without the `shr` (OPTIMIZE.md O9). When range analysis shows `i` is not negative, it isn't truncated first: `idiv` and `mod` then agree with truncation, and the shifts take `bit` as an integer. On `(-1, 0)`, which passes the bounds check, `idiv` would give word −1, so there `or i 0` comes first (M3). A run of constant stores that sets every element of a word, as an initialization is lowered, becomes one store of that word. A word is so always an integer in `[0, 2⁵³)` (or `null` before its first write, which bitwise operators read as 0). Storage selection lists the processor variables that hold words (`StorageInfo.words`: scalarized, keyed and table words; not memory), and the line optimizer chains constant steps on them (CODEGEN.md G10).

**Whole words.** The stores of such a run go to constant elements and, together, set every element of the word; it becomes one store, at the run's last store to the word, with the later of two stores to an element winning. The run is a stretch of a block holding only such stores and the references they go through. A store may use a reference made before the run or in a dominating block, as when GVN shares element 0's reference between `[false; 600]` and a later `a[0] = true`: `a[0] = true; a[1] = true;` after the declaration leaves word 0 one store of 3. Anything else, a read, a call or another store, ends the run, so nothing sees the word between its stores.

**When.** Packing is one of M6's candidates (research/ARRAY-GAP.md D1, revised). Its cost is its word accesses, in the words' cheapest storage, plus the bit arithmetic: `idiv` and `mod` per run-time index (and `or i 0` unless `i` is not negative), `shr` and `and` per read, a mask and `or` or `and` per store. A constant initialization costs one store per word. So it wins where initialization outweighs the accesses, and loses on arrays used in loops: a read takes four instructions more than memory, and a store reads the word first. Measured in `research/storage-choice/FINDINGS.md`: 1.8× to 2.2× memory's steps on access-heavy programs. It is also the fallback when nothing else fits. `--pack` packs every `bool` array that can be, wherever it fits or not. An array copied whole, or saved by a recursive function, isn't packed. Enum arrays could be packed the same way, `⌊53 / ⌈log₂ v⌉⌋` to a number; they aren't yet.

### 5.6 Strip-mining spanned and packed loops

A loop that walks a spanned array finds the same block for `C` steps running, and one over a packed array the same word for 53, but the `shr` (or `idiv`) and `and` (or `mod`) of every access hide that from loop-invariant code motion. After the accesses are rewritten, `storage::strip` splits such a loop at those boundaries, so the part is invariant in an inner loop and the offset is a counter of its own:

```text
outer(i):  if i < n then chunk else exit        ; the original test
chunk:     part = shr i, s    off0 = and i, C-1
           end = min((part + 1) << s, n)         ; the chunk's last, or n
inner(i, off): if i < end then body else outer(i)
body:      … shr i, s → part, and i, C-1 → off …
           inner(i + 1, off + 1)
```

`bank part` (or the word's `key` or `address` and its `load`) then leaves the inner loop by loop-invariant code motion (OPTIMIZE.md O7), in a loop that only reads the array. Only a counted loop is split: one header that tests `i < n`, with `i` a header parameter known not to be negative, `n` defined outside the loop, a single latch passing `i + 1`, every exit from the header, and a span of at least 8. The loop may have any number of edges in: an `if` with no `else` that falls into it, as the last unrolled iteration of a sieve does into the loop after it, reaches the header from both arms, and every such edge goes to the outer header with its own arguments. A loop with a `break`, a negative or varying step, or a counter range analysis can't bound is left as it is, as are loops with no such access. The outer loop keeps the original header's parameters, so values live out of the loop still come from it.

Measured in `research/storage-choice/` (`results-strip.md` against `results-nostrip.md`): of 126 runs, the 40 it changed all run fewer steps, 0.5% to 23% (23% on a sequential walk of banks, 10–15% on sieves, strings and enums), for 3 to 10 more lines; the other 86 are unchanged. It is on by default, and off with `--prefer-size`, where lines count first.

### 5.7 Tables of variable names (fallback)

Without memory, an array of more than a content category's 262 elements has no place except packing, which only takes `bool`s (research/ARRAY-GAP.md D3). A **table** array keeps each element in a processor variable of its own, `_a<id>_<k>` as scalarized arrays do, declared with `draw` as keyed names are, and finds its name at run time with a call into a `@counter` table, as Mindcode does. One entry serves two elements:

```text
; an access to element i          ; the table, after every function
set _tbi i                        ; entry k, for elements 2k and 2k + 1
op and _tbe i -2                  select _tbn lessThan _tbi <2k+1> "_a0_<2k>" "_a0_<2k+1>"
set _tbr <back>                   set @counter _tbr
op add @counter _tbe <table>
back: set name _tbn               ; then read or write @this name
```

`and -2` truncates the index and finds its pair's entry, and `select` (build 160) compares the index itself, which agrees with truncating it for every index the bounds check lets through (−1 < `i` < `N`). The bounds check must stay first: past the table the jump lands on any line, so `TableName` is pure but never hoisted above the check that guards it (it uses the checked index). An access costs five lines and seven steps, against two of each for keyed storage; the table costs a line an element and the declarations one per six, so a table holds at most 800 elements.

A **hybrid** keys elements `0` to `P − 1` (`P` even, at most a free category's size) and puts only the rest in the table: `jump <table side> greaterThanEq i P`, `lookup`, `sensor`, `jump <past>`, else the table call with its offset less `P`. A keyed element then costs four steps and a table element eight, and the table is `P` lines shorter. It takes only a category no keyed array needs, the largest left.

Initial stores run as a loop of table calls when the program wouldn't fit unrolled.

**When (research/ARRAY-GAP.md D3).** By default a hybrid table is a **fallback only**: it is used for an array when every other strategy has failed, packing included, the array isn't `bool`, and it has 263 to 800 elements. A program that compiled before keeps every layout it had; only arrays that used to fail compilation get a table. Measured in `research/storage-choice/results-tables.md` (`research/storage-choice/FINDINGS.md` §9): a table runs two to three times memory's steps, and loses to keyed storage and to packing wherever they fit, so the cost model doesn't weigh it against them. `--tables full`, `hybrid` or `both` makes the table forms ordinary candidates of the cost model instead, for benchmarking and overrides; full tables are never used without it.

### 5.8 Constant strings

**Decision M8: an array that never changes is the characters of a string.** On build 160, `read v "<text>" i` gives the code of character `i` in one instruction, with no declarations, memory or initialization:

```text
let weights = [3, 1, 4, 1];      read v "\u0003\u0001\u0004\u0001" i
weights[i]                       jump <stop> strictEqual v null
```

- **When.** Every store writes a constant to a constant index, no element is given two different ones, no whole-array copy reaches the array, and it has at most 4,096 elements. A store in a loop or in a function called many times is fine: it gives the element the one value it ever has, and definite assignment (SEMANTICS.md S10) puts every read after a store. The stores then go.
- **Elements.** A character is a code from 0 to 65,535. Numbers in that range, `bool`s (0 and 1) and enums (the variant's number) are read as they are; an enum with a number outside it is stored another way. Other integers take an offset, and fractions one divisor (2, 4, 5, 8, 10, … 1,000) that gives every value back exactly: one `op` after the read. Content is its `lookup` index, and the read is followed by `lookup`; a comparison with a constant then compares the index, with no `lookup`. Strings, units and buildings have no code.
- **Bounds.** Past either end `read` gives `null`, and no character is `null`, so the read does the check's work: one `jump <stop> strictEqual v null` after it replaces the two jumps before it. `strictEqual` tells `null` from 0. `read` truncates its index as M3 does, so the two agree on fractions.
- **Cost.** In the cost model (M6) a read counts as a memory access does, plus the `op` where one is needed, plus 4 steps once for the first run (CODEGEN.md G9).
- **Limits.** The game takes 100 KB of code (`LogicBlock.maxByteLen`), and a character is written in up to six bytes. A program's constant strings hold at most 8,192 elements in all; further arrays go elsewhere.

### 5.9 Small arrays through a jump table

**Decision M9: a small array updated at a run-time index is split into an arm for each element** (`storage::split`, research/MINDCODE-TECHNIQUES.md A13). `counts[i] += x` on a keyed array takes five steps: `lookup`, `sensor`, `read`, `op`, `write`. Split, each arm works on a constant index, so the elements are variables of their own (§5.1) and the tests on `i` are one `read @counter` (CODEGEN.md G4):

```text
read @counter "<lines>" i
op add _a0_0 _a0_0 x      ; arm 0
jump <rest> always
op add _a0_1 _a0_1 x      ; arm 1
...
```

- **When.** The array has 2 to 8 elements and one dimension, and only `elem` touches it: no call, whole-array copy or recursive function. Every access at a run-time index has its index proven in range (OPTIMIZE.md O10), and its element is used only in its own block. One access that can't be split keeps the whole array as it was.
- **What is copied.** The instructions from the `elem` to the last use of the elements selected there, and the one instruction that takes a loaded value: at most 8. Values they compute for later code become parameters of the block after the arms. Accesses to other arrays at the same index, among those instructions, get a constant index too.
- **An arm may end with the block's branch.** When the branch that ends the block tests a loaded value, as in `if a[i] > a[most] { most = i; }`, and nothing computed from the access on is used in another block, each arm copies the rest of the block and the branch with it, again at most 8 instructions. The test then reads the element's variable, and the arm leaves by the branch: `read @counter`, `select most …`, `jump` where `lookup`, `sensor` and `read` came before the `select`. The element would otherwise be copied to a variable for the test after the arms, which saves nothing. The program is also made without such arms, and they are kept only where the estimate (CODEGEN.md G11) is at least 5% lower: they take lines from tail duplication, which in `priority-queue` of `research/mindcode-bench` is worth more.
- **Cost.** An arm costs 2 steps to reach and leave. An access saves its own `read` or `write`, and the `lookup` and `sensor` when no memory block is given (none is counted with one, where an array at base 0 needs no arithmetic), weighted as in M6. The array is split when that comes out ahead and the copies add at most 400 IR instructions to the program.
- It runs before the rest of storage selection, which then sees an array with constant indices only. Not with `--prefer-size` or without speed trades.

**Decision M10: any other access by name may get a jump table of its own.** An element reached by a key is also a variable that a line can name (§5.3), so one access can go through arms `op add graphite-press graphite-press x`, `op add multi-press …` while the array's others keep their `lookup`. Unlike M9, the index needs no proof: `read @counter` with an index past either end of its string goes on to the next line (CODEGEN.md G4), which is the stopping arm. So the table does the work of both bounds checks for nothing, and a checked `a[i] += x` takes 3 steps, not 7.

- **When.** The array has one dimension and 2 to 256 elements, no memory block is given, and it is written at a run-time index (§5.8 is better for one that never changes). The access follows the rules of M9 for what is copied, and no second run-time index is used among it. An index that may be a fraction is truncated first, which costs a step.
- **Cost.** As in M9, less a step for each bounds check the index needs (OPTIMIZE.md O20). An access must save at least a step. Those that save the most for the lines they add are taken first.
- **How many.** The compiler makes the program with room for 950 IR instructions, tables included, then 700, then 450, and takes the first that fits a processor. It finishes that program and the one without tables, and keeps the one estimated to run fewer instructions (CODEGEN.md G11).
- The tests are a tree that halves the arms, not a chain, so that the estimate takes every arm to run as often as another.

---

## 6. Choosing a strategy

**Decision M6: compare the instructions executed first, then the program size.** (Revised: it was size first; see research/ARRAY-GAP.md D1 and `research/storage-choice/FINDINGS.md`.)

DOCS §8.1 makes the 1,000-instruction limit a constraint, and code generation meets it as it can (fills as loops, then no loop rotation). Below the limit a smaller program isn't faster, so each candidate strategy of a group is costed as a pair, compared in order:

1. **Instructions executed:** declarations (`⌈n/6⌉` `draw`s for keyed storage), the index arithmetic of every access (truncation, linearizing, base offsets, sharing, `lookup` and `sensor`), one instruction per `load` or `store`, and two per element copied, each counted by its **weight**. An initialization of more than 1,000 constant stores counts as the loop code generation will make of it: three steps an element.
2. **Program size:** the same counts, unweighted.

`--prefer-size` swaps the two.

**Weights.** An access's weight is the product of the trips of the loops around it. A loop's trips come from the counter its header tests: the span of its range, or from its constant start to the constant it's compared with, divided by its step (a constant, or the least value of a step whose range is known). Otherwise a loop counts 10. Only the tested counter is used: in `while p * p <= n { ...; p += 2; }` the range of `p` reaches `n`, far past where the loop stops. The estimate can still be off several times over: a step that varies is taken at its least, so the sieve's inner loop counts 2.6 times what it runs. It ranks candidates whose costs differ by more than that; closer ones can go either way, and the sieve of 2,500 entries over five banks keeps spanning though packing runs 8% fewer steps.

Eligibility comes first: scalarized only with constant indices (§5.1), a constant string only for an array that never changes (§5.8), memory only with a block of room and an eligible element type (§5.2), keyed only within a category's capacity (§5.3), spanned only for an array no single block holds, with enough blocks and memory that keeps objects (§5.4). When none fits, a `bool` array is packed if its words fit somewhere (§5.5), and any other array of 263 to 800 elements takes a hybrid table (§5.7); otherwise compilation fails, naming the array and why each strategy was ruled out.

As built, an array chosen for memory that doesn't fit the room left in the blocks (packing is largest first, first fit) falls back to keyed storage, or fails if it can't be keyed. A test-only option, `prefer`, forces a strategy wherever it is possible, so every program is also run through the strategies the cost model wouldn't pick.

In practice, scalarized storage wins whenever it is possible. Memory and keyed storage cost the same per access, except that a keyed run-time access also needs `lookup` and `sensor`, so memory wins when a block has room. The order of the two counts matters for packing, and for an array of 65 to 262 elements given only cells: spanned is smaller (no declarations) and keyed faster (two instructions an access, not four), so it is now keyed where it was spanned.

---

## 7. Variable names

DOCS §5.1: source names are never emitted, and storage is reused where safe.

**Decision M7: generated names, reused within a function.**

- **Names** have the form `_v7`: an underscore, `v` and a slot number. No content name starts with `_`, so no generated name can be a key of a keyed array (DOCS §5.5); no MLOG built-in does either (they start with `@`); and none reads as a number. Scalarized array elements are named `_a2_5`, for element 5 of array 2.
- **Reuse.** Within a function, two SSA values share a name when they are never live at the same time. Values are named in a walk of the dominator tree, each taking the lowest slot not held by a value live at its definition. In SSA this is an optimal coloring of the interference graph, so it uses as few names as the most values live at once.
- **Coalescing.** A block parameter prefers the name of its incoming arguments, and an argument the name of the parameter it is passed to, so the `set` that leaving SSA puts on the edge disappears (IR.md I1). This is a preference: code generation still emits the copies an edge needs, as one parallel copy.
- When several names would each save copies, the one that saves the most wins, a copy counting as often as its edge is estimated to run (CODEGEN.md G11). In `if v > best { best = v; }` in a loop, the value after the `if` takes the name the loop keeps `best` in, not `v`'s, which would be copied back on every pass.
- A value passed to a block parameter that has no name yet prefers the names of the parameter's other arguments. In `let mut x = u.locate_building(…); if not x.found { x = u.locate_building(…); }` the second `ulocate` then writes `x`'s own variables, with no copies after it.
- **Reserved.** A parameter that keeps its value across recursion without a save (CALLS.md C9, C10) keeps its slot for the whole function: no other value takes it, even after the parameter's last use.
- Element references (`elemref` values) get no name. What a `load` or `store` reads at run time is the offset or key operand of the `address` or `key` instruction, which is an ordinary value.
- **Across functions** two functions share slots when neither can be active while the other runs: neither can be reached from the other in the call graph. Each function's slots start above those of every function that can be active with it, callers placed before callees, and the functions of a recursive cycle one after another, since each can be active with the others. With static frames (CALLS.md §7) the interpreter checks this, as every value lives in its named variable shared by the whole program.

### 7.1 Checking it

The reference interpreter (IR.md §8) runs the program after storage selection on a model of MLOG storage: processor variables shared by every function, memory blocks of fixed capacity holding numbers (`bool` and enum values encoded, `null` refused), and keyed variables that only exist if their name is declared, so a write to any other name is lost and a read gives `null`. It can also keep every value in the variable it is named (M7), so a name shared by two live values changes what the program prints. As in MLOG, a `load` or `store` reads the offset or key from its variable when it runs, not when the `address` or `key` was made, so a name reused too early for an offset or key is caught too. The tests run every program through each strategy, and with names, and require the same output as before optimization.

---

## 8. Behaviors tested in game

The decisions above rest on these behaviors. Each can be checked with one program; the result decides the decision named. A section says when its behavior has been confirmed.

### 8.1 `lookup` order and names (M5)

**Confirmed for a v8 build.** The table, `content/v8.txt`, was read in game with the program below, for all four categories: `item` has 20 names, `liquid` 11, `unit` 56 and `block` 262. The game build is still to be named: the file is called `v8` until it is. The checker's constants (`constants.txt`) follow it, and they include the blocks.

With `block` the largest category, keyed arrays and the keyed stack go there first (§6, CALLS.md C6). A keyed stack whose depth is proved bounded declares only the names it can reach. Any other keyed stack declares all 262, which costs 44 declaration lines.

The program, for `item`; change the category, and start `i` higher for long categories, since a message holds about 400 characters:

```mlog
set i 0
lookup item c i
sensor n c @name
print n
print " "
op add i i 1
jump 1 lessThan i 30
printflush message1
```

### 8.2 A dashed name as a key (M5)

```mlog
draw triangle phase-fabric surge-alloy 0 0 0 0
lookup item c 11
sensor k c @name
write 5 @this k
read r @this k
print r
printflush message1
```

`5` means it works. Also check that `c` is phase fabric (index 11 in the seeded table).

### 8.3 Declaring without running (M5)

```mlog
write 7 @this "copper"
read r @this "copper"
print r
printflush message1
end
draw triangle copper lead 0 0 0 0
```

`7` means a name is declared just by appearing, and declarations can sit after `end`, where they never run.

**Settled by the game's source.** `LAssembler.var` names every operand of every line when the program is assembled, whether or not the line ever runs (research/OPTIMIZER-RESEARCH.md), so code generation puts the declarations after the program by default (CODEGEN.md G7). The program above has not been run in game.

### 8.4 `null` in a Memory Cell (M4)

```mlog
op div x 1 0
write x cell1 0
read r cell1 0
print r
printflush message1
```

`null` means memory keeps `null`, as the compiler assumes.

**Confirmed in game on build 160+:** memory blocks keep non-number values (objects).

**Build 160, from its source.** `MemoryBlock.write` stores `objval` when the value is an object and `numval` otherwise, and `read` gives back whichever was stored, so `null`, strings, content, units and buildings all survive. So memory takes arrays of any element type (§5.2), the stack holds any value, and blocks can be spanned (§5.4).

### 8.5 Fractional addresses and indices (M3)

```mlog
write 7 cell1 1
read a cell1 1.7
write 9 cell1 -0.5
read b cell1 0
lookup item c 1.7
sensor n c @name
print a
print " "
print b
print " "
print n
printflush message1
```

`7 9 lead` means `read`, `write` and `lookup` truncate toward zero, as IR.md §4.2 assumes. The bounds check makes the truncation of an in-range index the only case that matters, but the `or i 0` of M3 is left out only where this holds.

### 8.6 Memory block names (M4)

That linked blocks are named `cell1`, `bank1`, … by their kind, so the capacity can be read from the name.

### 8.7 The number of blocks (M5)

```mlog
print @blockCount
printflush message1
```

On build 160 this prints 262, the size of `content/v8.txt`'s `block` table. Another count means that the game's content has changed, and the table with it.

### 8.8 Constant strings (M8) and dispatch (CODEGEN.md G4)

```mlog
read a "\u0000\u0007\u0041" 1
read b "\u0000\u0007\u0041" 2
read z "\u0000\u0007\u0041" 0
set zn 0
jump 6 strictEqual z null
set zn 1
read n "\u0000\u0007\u0041" -1
print a
print " "
print b
print " "
print z
print " "
print zn
print " "
print n
print "\n"
set x 0
read @counter "\u0015\u0017" x
print "past"
jump 24 always
print "zero"
jump 24 always
print "one"
print " "
op add x x 1
jump 18 lessThan x 3
printflush message1
stop
```

Expected: `7 65 0 1 null`, then `zero one past `.

**Confirmed in game on build 160:** `read` on a string gives each character's code, `\u0000` included, and `null` before the start and past the end; `strictEqual` tells that 0 from `null`; `read @counter` goes to the line that character `x` names, and a `null` read leaves `@counter` alone, so the next line runs. A program with `\u0000` and other control characters in its strings survives being opened and saved in the logic editor.

---

## 9. Summary of decisions

| #  | Topic              | Decision                                                                     |
|----|--------------------|------------------------------------------------------------------------------|
| M1 | Array moves        | Merge `dst` into `src` when `dst` is unused before the copy and `src` after it; retarget a temporary built only to be copied into a sub-array |
| M2 | Arrays across calls | A parameter receiving one array shares its layout; otherwise copy in, and copy out if the callee writes it; one result array per array result; arrays local to recursive functions are saved by call planning |
| M3 | Element access     | `check`, `slot`, `address`, `key` replace `elem`; indices truncated with `or i 0` unless proven integers; constant indices fold |
| M4 | Memory blocks      | Named by `--memory`; capacity from the name; arrays placed at base offsets; any value (§8.4); an array larger than a block spans blocks through a table (§5.4) |
| M5 | Keyed storage      | Names from the content table of v8; arrays share one, each with a base, only when categories run out, base 0 for the one used most, the others by an `add` or a constant string; declarations after the last instruction (§8.3) |
| M6 | Cost model         | Executed instructions first, weighted by loop trips, then program size (`--prefer-size` swaps them); packing a candidate like the others (§5.5), forced with `--pack`; fail with reasons when nothing fits |
| M7 | Names              | `_v<slot>`; SSA values share a slot when never live together; coalescing as a preference, also with the other values that reach the same block parameter; a parameter recursion passes on unchanged keeps its slot (CALLS.md C9); functions that can't be active together share slots |
| M8 | Constant strings   | An array that never changes is a string read by `read` (build 160, confirmed in game, §8.8): one step, and one jump for the bounds check; numbers with an offset or divisor, `bool`, enums, content by `lookup` index (§5.8) |
| M9 | Small arrays       | At most 8 elements, every run-time index proven: an arm for each element behind one `read @counter`, the elements as variables, when that runs fewer steps and fits; an arm may end with the block's branch (§5.9) |
| M10 | Accesses as tables | An access by name of an array of up to 256 elements gets arms of its own behind one `read @counter`, which checks the bounds too, when that runs fewer steps and fits; an arm may end with the block's branch, as in M9 |
| M11 | Arrays in recursion | A parameter shares its argument's storage if no later use is overwritten by entering the function again; otherwise calls copy through a storage of its own, and the function keeps its own copy, which is saved if it is needed |
