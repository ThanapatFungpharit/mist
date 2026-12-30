# Code Generation

This document specifies how Mist turns the IR into MLOG text (DOCS §7.1 steps 10–12, §7.4). It comes after storage selection (STORAGE.md) and call planning (CALLS.md): every array has a layout, every value has a name (STORAGE.md M7), every function has a strategy, and every re-entering call has its `save` and `restore`. The emitted MLOG is then optimized once more, line by line (§6.1, G10).

---

## 1. Input and output

Code generation takes a program after `plan_calls` and returns MLOG text: one instruction per line, every jump target a line number, at most 1,000 lines (DOCS §6.1). It also returns a size report (§7).

**Decision G1: a list of instructions with labels, resolved to line numbers at the end.** Code is generated as a list of MLOG instructions (`codegen::line`) and label definitions. Jumps and return addresses refer to labels. After layout, each label gets the line number of the instruction that follows it, and every reference becomes that number. MLOG reads `name:` labels in jumps, but a return address must be a number stored with `set` (DOCS §7.3), so every label is resolved the same way and none is emitted.

---

## 2. Values and operands

**Decision G2: operands.**

| IR operand                      | MLOG                                                                  |
|---------------------------------|-----------------------------------------------------------------------|
| a value                         | its name (STORAGE.md M7)                                              |
| a `number` constant             | a number literal (§2.1)                                               |
| a `bool` constant               | `1` or `0` (IR.md I2)                                                 |
| an enum constant                | its variant's number (IR.md I2)                                       |
| a `str` constant                | a string literal                                                      |
| a content or team constant      | `@copper`, `@sharded`, …                                              |
| `undef`                         | `null`; a copy of `undef` emits nothing                               |

An element reference (`elemref`) is never an operand of an MLOG instruction: a `load` or `store` reads what made it (§3.2).

### 2.1 Number literals

DOCS §5.5 records that a literal MLOG can't parse silently becomes a variable name that reads as `null`. So only three forms are emitted:

- an integer of magnitude at most 2⁵³, written in digits,
- a number of magnitude above 2⁶³ as a whole number and a power of ten, such as `1e300` or `25e18`, and
- any other finite number in plain decimal notation, no exponent (`0.1`, `2.5`), spelled so that **the game** reads it back as exactly that number (`numbers::spell`).

The game's reader (Arc's `Strings.parseDouble`) is not correctly rounded: it computes `(whole·10^k + dec) / 10^k` with longs and ignores fractional digits past the 18th, so about one in six shortest round-trip decimals reads back one ulp off (`0.9452706955539223` reads as `…224`). `spell` tries the shortest form, then 1 to 40 significant digits, each with the game's reader ported verbatim (`numbers::game_value`, checked against the Java code). Folding never produces a constant with no such spelling (`analysis::fold::number`), and a number literal in the source means what the game reads for it (`literal_value`), so the compiler computes with what the processor holds. The emulator reads literals the same way.

**Large numbers** can't be written in digits: past 2⁶³, those aren't read as a number (DOCS §5.5's own example, −2⁶³, isn't). With an exponent, the game reads the whole number before it and multiplies by `Math.pow(10, exponent)`: `op angle r 1e300 1` and `op len r 1e300 0` gave what they give for that number (`crates/mist-vm/tests/game.rs`). There is no dot, since a fraction before an exponent is not read alike by all versions from build 160 on. The result is rounded twice, so `spell` checks this form too, with more digits if need be. An infinite literal would be read as 0, so a literal of the source that isn't finite is an error (GRAMMAR.md D2). A constant that is computed and has no spelling is rejected, naming it.

### 2.2 Reserved names

Generated names all start with `_` (STORAGE.md M7), and no content name does. Code generation adds:

| Name       | Holds                                                    |
|------------|----------------------------------------------------------|
| `_ret<n>`  | The return address of function `n`                      |
| `_r<k>`    | Result `k` of whichever function returned last (CALLS.md C4) |
| `_sp`      | The stack pointer                                        |
| `_t<k>`    | A temporary inside one IR instruction's code (§6)        |
| `_s<k>`    | A constant string read in several places, or longer than 64 characters (§3.4) |

`_v<k>` and `_a<n>_<k>` (STORAGE.md M7) don't clash with these, and labels (`_l…`) are never emitted.

Two kinds of names don't start with `_`, because other processors read and write them by name: an exposed variable is written under its own name (MINDUSTRY.md W6), and a helper processor's protocol uses `mistcall`, `mista<k>` and `mistr<k>` (CALLS.md C7). The line rewrites of §6.1 treat only `_` names as their own, so they never drop or delay a write to these.

---

## 3. Instructions

**Decision G3: each IR instruction becomes a fixed sequence of MLOG instructions.**

| IR                                   | MLOG                                                         |
|--------------------------------------|--------------------------------------------------------------|
| `v = copy x`                         | `set v x`, nothing if `v` and `x` have the same name         |
| `v = op x, y`                        | `op <kind> v x y`                                            |
| `v = neg x`                          | `op sub v 0 x`                                               |
| `v = lnot x` (a `bool`)              | `op equal v x 0`                                             |
| `v = lor x, y` (`bool`s)             | `op or v x y`: bitwise on the encoded 1 and 0 (IR.md I2)     |
| `v = not x` (bitwise)                | `op not v x 0`                                               |
| `check i, N`                         | §3.1                                                         |
| `slot`, `address`, `key`             | nothing: the `load` or `store` that uses it emits the access |
| `v = load e`, `store e, x`           | §3.2                                                         |
| `copy_array`                         | §3.3                                                         |
| `v = text_read "…", i`               | `read v "…" i`, §3.4                                         |
| `call`, `save`, `restore`            | §4, §5                                                       |
| `mindustry print(x)`                 | `print x`                                                    |
| `v = mindustry builtin(@x)`          | `set v @x`                                                   |
| `c = mindustry lookup(cat, i)`       | `lookup cat c i`                                             |
| `s = mindustry sensor(c, @name)`     | `sensor s c @name`                                           |

### 3.1 Bounds checks

`check i, N` stops the program unless `0 ≤ trunc(i) < N`. For an integer `N`, that is `i > -1` and `i < N`, so it is two jumps to one shared `stop` placed after the program's last instruction:

```mlog
jump <stop> lessThanEq i -1
jump <stop> greaterThanEq i N
```

A check right before the read of a constant string (STORAGE.md M8) that needs both jumps is one jump after it instead, `jump <stop> strictEqual v null`: past either end the read gives `null`.

A side is left out only when it is proven to pass (OPTIMIZE.md O20). A constant index that inlining made out of range (STORAGE.md M3) keeps its failing side. `null` passes as `0`, as in `read`.

### 3.2 Loads and stores

| Element made by          | `v = load e`             | `store e, x`              |
|--------------------------|--------------------------|---------------------------|
| `slot a, k`              | `set v _a<n>_<k>`        | `set _a<n>_<k> x`         |
| `address cell1, o`       | `read v cell1 o`         | `write x cell1 o`         |
| `key s`                  | `read v @this s`         | `write x @this s`         |
| `key "name"`             | `set v name`             | `set name x`              |

The offset or key is read when the `load` or `store` runs, as the interpreter models it (STORAGE.md §7.1), and names keep it live until then.

### 3.3 Whole-array copies

`copy_array dst[i…], src[j…]` copies the `n` elements of the selected sub-arrays one by one, unrolled: one `set` for a scalarized source or destination, a `read` and a `write` through a temporary otherwise. A run-time leading index is linearized once into a temporary, as for an `elem` (STORAGE.md M3), and each element adds its constant offset; a keyed element needs its own `lookup` and `sensor`. The source is read in full before the destination is written when the two arrays share storage.

### 3.4 Constant strings

`text_read` (STORAGE.md M8, OPTIMIZE.md O15) reads a string literal. Tail duplication may copy the line, and the game limits the code's length (G6), so a string read in several places, or longer than 64 characters, is held in a variable `_s<k>`, set in the first-run block (§8): processor variables keep their values from run to run.

---

## 4. Control flow

**Decision G4: blocks in reverse postorder, falling through where possible.**

- The entry function comes first, at line 0, then the other functions in order. **Only functions reachable from the entry in the call graph are emitted** and counted: a function that is never called, or only called by one that never is, emits nothing (CALLS.md §3 removes it before). Within a function, blocks are laid out in reverse postorder of the control-flow graph.
- **Two such orders are tried.** The plain one puts a loop's body after everything that follows the loop, so each way out ends with a `jump … always` back, which only tail duplication (G10) takes away, while lines last. The other keeps the blocks of a loop together (`facts::nested_order`): of the ways out of a block, those that leave the most loops are followed first, and so are laid out last. What follows a loop then stands right after it, where its test falls through. Neither is always better, as duplication starts from different jumps, so both are generated, each with loop tests at the top and at the bottom, and the estimate chooses.
- `jump b(args)` emits the copies of its edge (§6) and then `jump <b> always`, left out when `b` is the next block laid out.
- `branch cmp x, y ? b1 : b2` emits `jump <b1> cmp x y`, then the `otherwise` edge as for `jump`. An edge that needs copies gets its own few lines: when only `b1`'s edge has copies, the condition is negated so that the copies are on the fall-through side; when both have, the `then` edge jumps to its copies, placed after the `otherwise` edge's jump.
- **A loop's test is copied to its bottom.** On a back edge that would emit `jump <header> always`, the header's instructions and its test are emitted in its place, jumping back into the loop when the test holds and on to the exit otherwise. Each pass then runs one jump instead of two, for a few more lines, as the header itself stays: the first test, and a loop that runs zero times, are unchanged. The copy runs after the edge's copies, exactly as the header would, once, so `break`, `continue` (which jump to the header or to the update before it) and nested loops behave as before. A header of at most 16 instructions is copied when the edge back into the loop needs no copies and the header neither calls a function nor binds a unit (the emitter tracks return labels and the bound unit along the code); a test that reads the world or calls `rand` is copied too, since the copy runs in place of the header, as often. The copy is emitted with no unit known to be bound, as the header is. **Both are generated**, tests at the bottom and at the top, and the one whose estimated executed count (G11) is lower is kept among those that fit; on a tie, the test at the top, since tail duplication (G10) has then saved the same jumps. A test split over several branches (`while a and b`), for example, gains nothing at the bottom.
- A jump that is emitted anyway, into a block with no instructions that only branches on a condition settled where the jump leaves (OPTIMIZE.md O9), goes straight to the side that branch takes when that side needs no copies. The IR keeps such a block when its parameters are used further on; in MLOG they are only the copies on the edge. A fall-through stays one, since jumping past the branch would add a line and run as many. When the branch tests one of the block's own parameters, it is settled when the ranges of what the edge passes decide it (OPTIMIZE.md O10): entering `while x > 0` with `x = i` and `i ≥ 1` proved skips the test. `equal` and `notEqual` are never settled this way, for their tolerance.
- **Tests of one value become one `read @counter`** on build 160 (`analysis::dispatch`): a `match`, or an `if` chain. `read @counter "<lines>" x` goes straight to the arm, character `x` of the string being the arm's line; the tests then emit nothing. A value past the string reads `null`, which leaves `@counter` alone, so the arm for it comes right after the `read` (confirmed in game, STORAGE.md §8.8).
  - **Which tests.** At least three tests of one value against constants, each after the first alone in a block reached only from another of them. The value is a number, an enum or content. A number must be an integer or `null`, which reads as 0 in both (`integral_values`), since `read` truncates its index and a fraction would pick a wrong arm. `<` and `>=` with integer constants also work on a fraction that is proven not negative: truncating it changes none of them.
  - **The index.** Characters stand for the values 0 up, so a value that may be negative, or whose cases start high, takes an `op sub` first. Content takes `sensor x @id` (its `lookup` index). With either, at least four tests. `null` reads as index 0, and so does content `lookup` doesn't know, such as `@air`, floors and missiles (MINDUSTRY.md §5.3), so when a case names the content with index 0, its arm's entry tests for that content first. A string is at most 512 characters.
  - **Past the string.** `read` then gives NaN, `@counter` keeps its value, and the next line runs. So a value with no proven range needs no check: the arm for the values the string doesn't cover, usually the default, is laid out right after the `read`. When every value has a character, the line ends its block.
  - The dispatches of a function are found before any code is emitted: a jump past a settled branch, and a loop test copied to the bottom, must not go to a test that emits nothing.
  - Characters outside printable ASCII, `"`, `\` and `{` are written as `\uXXXX`.
- `end` emits `end`.
- `unreachable` emits nothing.

**Decision G8: no final `end`.** Past its last line, MLOG starts the program over, just as `end` does. So when the last line is an `end`, it is left out, and every jump to it goes to line 0 instead. A `jump 0` stays inside the program, so the logic editor keeps it when it reads the code back; a jump past the last line might not survive that. The exception: when something already jumps to line 0, such as a loop whose header is line 0, the `end` stays. Otherwise a `jump 0` could mean either a loop or a fresh run, and the emulator, which counts runs, couldn't tell them apart (`Output.restarts_at_zero`). In the game the two are the same.

### 4.1 Calls (call by address)

DOCS §7.3, with CALLS.md C4 and C5:

```mlog
set <callee params> <args>        ; one parallel copy (§6)
set _ret<n> <line after the jump>
jump <callee> always
set <dest k> _r<k>                ; for each scalar result
```

- **Array arguments and results** emit nothing: storage selection made the callee's array parameters share the caller's storage, or copied them in and out (STORAGE.md M2).
- **A tail call** (CALLS.md C4) copies the arguments, then `set _ret<g> _ret<f>` and `jump <g> always`. Nothing after it in the block is emitted: the block returns exactly the call's results, which `g` leaves in `_r<k>` for `f`'s caller.
- **In a loop**, arguments that don't change and the return address are set once before it (G14).
- **A function's entry** is its first block's label. Its parameters are its own names, so the callee needs no code to receive them.
- **`return x…`** emits `set _r<k> x` for each scalar and `set @counter _ret<n>`.
- **Returns on the stack.** A function that uses a memory stack (CALLS.md C5) keeps its return address there instead of in `_ret<n>`. A call moves `_sp` to the start of the called function's part (§5), writes the line after its jump there, `write <line> cell1 _sp`, and jumps. `return` is `read @counter cell1 _sp`, with `_sp` at the same place: a function that calls nothing on the way doesn't move it at all. The function's own `save`s then write no return address. The check of the `save` before the call counts that slot; a call with no `save` before it, from outside the recursion, checks for one slot itself. A tail call between the two conventions moves the address across: read into `_ret<g>`, or written from `_ret<f>`. The keyed stack keeps `_ret<n>`: `read @counter` can't read a keyed name.

---

## 5. The stack

`save` and `restore` use the stack of CALLS.md C6. The stack pointer `_sp` starts at `0`: a variable that was never set reads as `0`.

**Decision G18: the emitter knows which slot `_sp` is at.** When a function is called, `_sp` is at slot 0 of its part of the stack (CALLS.md C12), and again when it returns, so it is `0` whenever the program reaches `end` and MLOG starts it over. In between, `_sp` moves only when the next slot used is another, by one `op add` or `op sub` for any distance. A re-entering call moves it past all slots of its `save`, which is the called function's slot 0. At the start of a block, `_sp` is where the block before left it if that is the only way in, for both sides of a branch; otherwise it is at slot 0, and the blocks before go back there. A block without instructions counts as having other ways in, since a jump may go past it (G4).

**Memory stack** (`--stack cell1`), for `save v1, …, vn, @ret` with `s` slots:

```mlog
jump <stop> greaterThan _sp <capacity - s - 1>
op add _sp _sp 1
write v1 cell1 _sp
…                                  ; the same for each value
op add _sp _sp 1
write <line> cell1 _sp             ; the call: slot 0 of the called function
```

and `restore` the reverse, `op sub _sp _sp 1` then `read`, last value first. Slots that are already written or not needed yet are passed over: `op sub _sp _sp 3`.

**Keyed stack**: each `write` and `read` goes through `@this`, with its key made by `lookup <category> _t0 _sp` and `sensor _t0 _t0 @name`. `_ret<n>` is written to slot 0, and the check is for `s` slots.

The overflow check is the one jump before each `save`, left out when the depth is proved bounded (CALLS.md §6), or when a `save` of at least as many slots dominates it in the same function, which `calls::bound::drop_covered_checks` checks: both are for slots from the start of the same part, so the first check already showed room. Where `_sp` is at slot `k`, the check compares it with `k` more.

---

## 6. Copies and temporaries

**Decision G5: copies on an edge or into a callee are one parallel copy.** The targets are distinct names, and the sources are read before any target is written: copies are ordered so that a target is written only after every copy that reads it, and a cycle (`a ← b`, `b ← a`) is broken through a temporary. A copy whose source and target have the same name disappears; coalescing (STORAGE.md M7) makes most of them do so.

**Temporaries** (`_t<k>`) live only within the code of one IR instruction, or one parallel copy. No call happens inside one, so every function can use the same few.

---

### 6.1 Optimizing the MLOG

**Decision G10: the emitted lines are optimized before labels are resolved** (`codegen::post`). Each rewrite keeps what the program does (a merged `wait` up to tick rounding, below) and runs no more instructions on any path (DOCS §8.1). Every rewrite but tail duplication repeats until none applies; none adds a line, so their order is fixed and not searched. Tail duplication, which spends lines, is then a beam search (below):

- **Constants.** `op` on two number constants becomes `set` when the result is an integer of at most 2⁵³ (whose literal reads back exactly, OPTIMIZE.md §2): `op div x 8 2` becomes `set x 4`, while `op div x 7 2`, a fraction, and `op div x 7 0`, `null`, stay; a conditional `jump` on two number constants becomes `jump … always` or goes. So does one that compares the same two operands as a jump before it in the same straight run, which failed, while neither operand was written since: the same comparison fails again, and its opposite holds. Content at a constant index folds too, as tail duplication leaves it when it copies a loop's first passes over a keyed array: `lookup block x 0` becomes `set x @graphite-press`, the content at that index of the table storage selection used for the target version (STORAGE.md M5, §8.1), when the index is an integer in range; `sensor y @graphite-press @name`, or of a generated variable set to that content earlier in the straight run, becomes `set y "graphite-press"`; and `read x @this "graphite-press"` becomes `set x graphite-press`, `write v @this "graphite-press"` `set graphite-press v`, when the name is a keyed element's the program declares (STORAGE.md §5.3, "Constant keys"). A table's elements, whose names start with `_`, keep their `read` and `write` (STORAGE.md §5.7), and so does a name nothing declares: a `write` by key to it does nothing. The other rewrites then treat the name as any constant key: `lookup`, `sensor`, `read`, `op or _v2 _v3 16`, `write` become `op or graphite-press graphite-press 16`.
- **Unreachable lines** go: those no path from line 0 reaches. A `set @counter x` goes only to a return address when every such `x` is set only by return-address lines; otherwise, as for an `@counter` table, it may go anywhere. The declarations placed after the program (G7) stay: they are there to be named.
- **Copy propagation** within a straight run of lines: after `set t x`, with `t` a generated variable and `x` a constant or a generated variable, a read of `t` reads `x` until either is written. A built-in such as `@tick` is never propagated: it may change between lines.
- **Copy propagation past jumps**, where the straight run ends: when every line that writes a temporary `t` (`_v…`, `_t…`) is the same `set t x`, with `x` a constant or a generated variable, a read of `t` reads `x` if every path to it from line 0 runs one of those `set`s and none writes `x` after one and before the read. Paths follow the lines' control flow, every line where a `set @counter` could go anywhere. Tail duplication repeats a `set`; jump tables (STORAGE.md M9, M10) split a run into arms. In `research/mindcode-bench`, `lru-cache` loads an element of a variable array into a temporary before a table and reads it in each arm, 16,291 steps before and 14,296 after.
- **Dead lines**: a `set` or `op` (or `lookup`, `select`, `packcolor`) whose generated variable no path reads before it is written again. Liveness follows every jump, `end` and the last line to line 0, and a line that writes `@counter` to the places above. Generated variables are only read by the lines that name them (STORAGE.md §7): no keyed `read` reaches them. The results of `ucontrol getBlock` and `within`, `ulocate`, `radar`, `uradar` and `unpackcolor` are written, not read, but such a line may leave them as they were, so it never makes an earlier write of them dead.
- **Fusion**: a line that writes `A`, then, within the next 8 lines of the same straight run, `set X A`, with nothing in between reading or writing `A` or `X`, and `A` dead after: the line writes `X` itself and the `set` goes. `op add _v2 _a0_0 1` then `set _a0_0 _v2` becomes `op add _a0_0 _a0_0 1`; `t = a + b; a = b; b = t` takes three lines instead of four.
- **Computing in place** (`post::coalesce`), last of all: `set X A` goes, wherever its lines are, when `X` can hold the value of the temporary `A` all along. The lines that give `A` that value write `X` instead, and those that read it read `X`. `X` is a generated variable or a keyed element the program declares. It holds when no line reads the old `X` after one that gives the value, on any path before `X` is written, and none writes `X`, by its name or by a run-time key, while `A` is still needed. So an element set in both arms of an `if` and read much later takes no copy, which fusion, looking at 8 lines of one run, can't see. It comes after tail duplication, as constants are followed through temporaries only.
- **Repeated operations**: an `op` or a `lookup` on constants and generated variables that a line before it in the same straight run made already, with nothing it reads written since, goes when its variable still holds the result, and otherwise becomes a `set` from the one that does. Not `op rand`. A `while` inside an `if` on the same condition leaves such pairs once its first test stands apart from the loop: `if n % p == 0 { while n % p == 0 { … } }` computes `n % p` once before the first pass, and the second jump is settled by the first.
- **Built-ins read in place**: `set t @b` right before the one line that reads `t`, once, after which `t` is dead: that line reads `@b`, and the `set` goes. `set _v0 @links` then `op mul _v0 _v0 50` becomes `op mul _v0 @links 50`. Only the very next line: a built-in may change between any two lines, and the merged read observes it one line later, which the program can't tell from the original. An exposed variable (MINDUSTRY.md W6), which another processor may write between any two lines, is read in place the same way, and so is a linked block's name: `set _v0 job` then `print _v0` becomes `print job`.
- **Exposed variables fused from the next line only.** Fusion into an exposed variable (`op add _v0 job 1` then `set job _v0` becomes `op add job job 1`) takes only the very next line, so the write happens at most a line earlier, which no other processor can tell apart. Fusion into a generated variable looks 8 lines ahead, as above.
- **Print merging.** Adjacent `print`s of constants in a straight run become one `print` of their text, number constants written as `print` writes them. A straight run of `print`s, with only lines that write variables between them, becomes one `print` of a template, `{0}` where each value was printed, and a `format` of each value in its place: `print "links={0} half={0}"`, then `format _v0`, `op div _v1 _v0 2`, `format _v1`. `format` fills the placeholder with the lowest number, first occurrence first, so the values land in order. Only when no printed text can hold a placeholder (no string constant printed contains `{`, and no `str` value is printed but one that only ever holds such constants, as `if n == 1 { " crate" } else { " crates" }` does: numbers, content and `null` can't; a `printchar` might print the `{` of one) and the text buffer is proved to stay under its 400 characters through the run: an upper bound on its length before each line, from the constants and 64 for each value, along every path since the last `printflush` or `draw print`. A value known to print less counts for that: an integer of a known range, or a string of known constants, but at least 3 in the template, for its placeholder. When the whole run doesn't surely fit, the template takes as many of its prints as do. A `format` of a constant, as tail duplication may leave, goes into the template. `print` stops at 400 characters and `format` doesn't, so near the limit the two would differ.
- **Wait merging.** Adjacent `wait`s of constant times that no jump enters between become one `wait` of their total, a time of 0 or less counting as 0 (such a `wait` still yields one tick). The game counts a `wait` in whole ticks, rounding each up (`LExecutor.WaitI`), so the merged wait is shorter by less than a tick for each wait merged, never longer. The world model (`mist_vm::world`) logs waits with nothing logged between them as one wait of their total, so the reference run and the emulated MLOG agree either way.
- **Bitwise chains** on packed words (OPTIMIZE.md O14): `op or A W c1` then, on the very next line, `op or B A c2`, with `A` either `B` or a generated variable dead after, becomes `op or B W (c1 | c2)`; the same for `and` and `xor`, and with either operand order. `W` must hold a packed word (STORAGE.md §5.5), always an integer in `[0, 2⁵³)` or `null`, and the constants be integer literals in `[-2⁵³, 2⁵³)`: every step then stays in that range, where a double is exact. Only the very next line, as a run-time keyed `read` or `write` may reach `W` between two lines. A loop that stores into a packed array, unrolled, sets each word once per run of bits instead of once per element: the prime sieve's thirteen `op or multi-press multi-press …` become one.
- **Return addresses threaded.** A return address (`set _ret<n> L`, or the line a call pushes, §4.1) whose line `L` is `jump M always` becomes `M`, as a jump to `L` would: the call returns past the jump, which ran on every return, and the jump goes once nothing else reaches it. `if c { f(); } else { g(); }` returns from each call to the line after the `if`. Never through a jump past the end, to line 0 (G8).
- **Values kept across calls.** `set X v`, with `X` a generated variable that already holds `v` (a constant or a generated variable), goes. What each variable holds is known along a straight run of lines, and across a call whose return address is the line right after its jump and nothing else enters there (no jump, no table entry, no other return address): what the called function may write, and every function it calls in turn, is forgotten there, the rest kept. So `f(2, a); f(2, b)` sets `f`'s parameter `k` to 2 once, when `f` writes `k` nowhere. When every call of `f` passes the same 2, copy propagation past jumps reads 2 in `f` itself, and `k` isn't set at all. Across calls only once tail duplication is done, as the last rewrite: copy propagation stops at the return address, so until then the second `set` is where a copy of `f` made after the call takes `k = 2` from, to fold what depends on it. When a `set @counter` other than a return could go anywhere, nothing is known across calls.
- **Jumps**: a jump to a `jump … always` goes to its target; a jump to the next line goes; `jump A if c` right before `jump B always` and `A:` becomes `jump B if not c`, once tail duplication is done: until then, `jump B always` is where a copy of `B` may go, and fold with what the lines before it set. In `research/mindcode-bench`, `primes-trial` copies its loop's first passes, where `d * d` folds to 4, this way: a `set` already held going between the two jumps had let them become one, 7,411 steps where it now runs 7,143.
- **`select`** (decision G17). A jump whose two ways only set generated variables to constants or other variables, and then meet, becomes one `select` for each variable: `jump L c` over `set x a` is `select x c x a`. A variable that both ways set to the same value gets a `set` instead, which copy propagation then reads through, and so does a `select` whose two values copy propagation made the same. Only when no way gets longer: one variable for a jump over one `set`, as many as the shorter way has lines, its jump included, for an `if` with an `else`. Done before tail duplication, and again after it. A `select` can keep tail duplication from saving more, so code is generated both with and without them, and the estimate chooses (G11).
- **Tail duplication**: `jump L always` is replaced by a copy of the lines at `L`, up to 12, ending with their own unconditional jump, `end`, `stop` or return. The copy runs the same lines and saves the jump each time. When no such line comes within 12 and some jump in between leaves the copied lines, the copy ends with `jump` to the line after them: the same count when it falls through, one fewer whenever it leaves early. **A join's one reader of an edge copy** is copied the same way: when the jump comes right after `set t x` (the copy into a block parameter that the code generator makes on each edge into a join, G5) and the lines at its target, straight and within 12, reach a line that reads `t` for the last time, those lines are copied, ending with `jump` to the line after them. The copy runs as many lines as the jump did; copy propagation then reads `x` in it, and the `set` is dead. Once no jump is left to the join, the predecessor that falls into it loses its copy the same way, so `if c { 7 } else { i }` feeding `v * i` runs `op mul _v3 7 _v0` on one edge and `op mul _v3 _v0 _v0` on the other, one line fewer each. Hoisting one arm's copy above the branch instead (`set v x`, then a jump past the other arm's `set v y`) runs the same number of lines on each path as the copy and the jump it removes, and more than a copied tail, so it isn't done. Copies cost lines, so they are made while the program fits, chosen by a **beam search 4 states wide** (`post::duplicate::WIDTH`; never fewer than 3). A state is a program with the other rewrites applied. When every possible copy fits, its one successor makes them all. Otherwise it has a successor for each of a few distinct choices: the most executed first (by the estimate of G11), the most executed for each line spent, the first without its top copy, and the top copy alone. Every successor is cleaned up by the other rewrites, all of them at once on threads (DECISIONS.md V8), then ranked by the estimated instructions executed (G11), which each copy keeps true, then by *more* lines: a copy the estimate gives nothing may still save its jump, and a trade is never refused only for its size (OPTIMIZE.md O1). The best distinct programs go on (label names don't tell programs apart), the most-executed-first line of states always among them, and the best state seen is kept, so the result is never worse than greedy duplication by the estimate. Copies are made, and states compared, in a fixed order, so threads never change the program. Widths 3, 4 and 6 run every program of the bench and of `research/mindcode-bench` in the same number of instructions.

The size report's spans are kept by marker labels, so lines added or removed are counted in their function.

**Decision G14: invariant call-frame setup is hoisted out of loops** (`_hoist_frames`). Once, after the rewrites of G10 and before tail duplication, a `set D V` in a loop moves into a new preheader that runs once each time the loop is entered: above all a call's arguments and return address (`set <param> <arg>`, `set _ret<n> <line>`, §4.1), which the code generator emits on every pass and the IR's loop-invariant code motion (OPTIMIZE.md O7) never sees. A loop is a part of the lines that control can go round, entered at one line, found on the control flow of the lines with each call's jump going on to the address it returns to, rather than through its function's `set @counter`; what a call runs, its function and every function that one calls in turn, belongs to the loop. `D` is a generated variable that nothing else the loop runs writes and that isn't live where the loop is entered; `V` a constant, a return address or a generated variable that nothing the loop runs writes; and every pass round the loop runs the line, a call counting as one that comes back unless its function can end the run, so no path runs more lines. The loop must be entered only by jumps, which now go to the preheader, and by falling through from the line above it; where a `set @counter` that isn't a known return could go anywhere, nothing moves. The preheader weighs what enters the loop (G11). In `for i in 0..n { s += f(m, i); }`, with `f(k, x)` not inlined, `k = m` and the return address are set once and only `x = i` on each pass. Two calls of one function in a loop set its frame twice on each pass, and a call on some passes only stays where it is: set before the loop, it would run once more when no pass calls.

### 6.2 How often lines run

**Decision G11: lines are weighed by a static estimate of how often they run, kept true through the rewrites.** The loop layout (G4), tail duplication (G10) and the size report weigh each line by how often it is expected to run per run of the program. Nothing is known at compile time about the world a program reads, so the estimate rests on the program's shape, on what its values are likely to be, and on where its branches go when it is run for a while on stand-ins (`analysis::frequency`, `analysis::guess` and `analysis::trial`; the first two after Wu and Larus, "Static branch frequency and program profile analysis", 1994):

- **Values.** A number is taken to lie anywhere in a *spread*, each place as likely: a constant; what an operation makes of its operands' spreads; `[0, n)` for `rand(n)` and `% n`; 0 to 20 for `@links`, and for an unknown value that says how long a counter runs (its bound, or its start when it runs to a constant); the codes of a constant table; and for the counter of a loop, where it starts to where it ends. The tests passed on the way to a block, the nearest 64, narrow it. A spread is a guess, unlike the ranges of OPTIMIZE.md §7, and only the estimate may use it. A proven range narrows a spread, and compares a value that has none, but never says how long a loop runs: ranges are widened until they hold, often far past every value.
- **Loops.** A loop is run on the means of its values, up to 1,000 laps, to see which lap leaves it. A test that moves in a straight line for three laps is taken to go on so, which covers counters, strides and bounds that aren't constant; the others are run to the end: `n = div_floor(n, 10)`, `d * d <= i`, a binary search. Only a test that every lap comes to counts, and only while it moves one way: `n % d` on means tells nothing. Where O26 of OPTIMIZE.md copied a loop's test to each way back, the copies count as one test, and the first test, before the loop, goes in as often as a loop with its test at the start would: `T / (T + 1)`. The checks of array indices end no loop. After a loop, its counter lies where the test stopped it, not anywhere on its way there: so the loop that does the laps left over by O21 is taken to run a few. The branch that ends a loop stays with `T / (T + 1)`, `T` being its laps, or 10 where they can't be told, or where the guess says that the loop never runs: nobody writes such a loop. An unknown bound is guessed, rather than the laps to it, so that a loop is taken to run as long whether or not its body is repeated (O21): otherwise the copies and the laps left over would each count 10 laps, five times the work for 4 copies, and the program without them would be picked.
- **Other branches** go each way with the chance that the test holds for values anywhere in their spreads, a value being no constant it was already told apart from, and a bit being set half the time. Where nothing is known, a branch out of a loop (a `break`) stays with 0.8, two values are equal with 0.16 (Wu and Larus's opcode heuristic), and any other branch is even. A test that puts one of its sides in the place of the other, `if x > best { best = x; }`, holds with 0.25, whatever the spreads: each new best is harder to pass. An edge into `unreachable` is never taken, and two edges into one block share its chance.
- **Trial runs** (`analysis::trial`). Once storage is selected and calls are planned, each program that the compiler chooses among is run three times, with `@links` as 5, 10 and 20: half of the 10 that the spreads take it to be, that, and twice. Each run takes at most 100,000 IR instructions, and each branch is counted. A branch's chance is then what was counted, with the guess of the rules above as one more time through it, until it has gone each way once: a guess of 0.99 counts for 100 laps, an even one for two. So the estimate knows what tests on arrays do, and indices that don't move evenly (`i = 2 * i + 1`). `rand` gives numbers that look random, the same on every compilation.
  - **The unknown.** What only the world knows, such as what a sensor gives, is unknown, and so is all that is worked out from it. A run goes each way of a test on it as often as the guess says, never into `unreachable`. That way is made up, so until the ways meet again, no test counts; and where they meet, what depends on the way is unknown too: a block's parameter, unless each way passes the same calculation, what a loop between them left, and what either way writes. A branch that was once unknown, or come to by a made-up way, keeps the guess alone: what is known of it at times, such as on the first lap, isn't typical. So programs about the world mostly keep the guesses.
  - **The end.** A run ends with the program, at a failing check, after its steps, or at anything it doesn't model. The laps of a loop that it ends in don't count, as nothing tells how many were left.
  - It weighs lines, and may never tell what a program does. The choices made before storage is selected (OPTIMIZE.md O21, O23) use the guesses alone, and so does `--no-speed-trades`.
- **Blocks**, per call: the entry runs once; each loop, innermost first, is solved for the chance `c` of coming back to its header, which then runs `1 / (1 − c)` times for each entry (at most 10,000, also for a loop that never ends, whatever its length); frequencies then flow along the edges in reverse postorder.
- **Functions**, per run: the entry function runs once, and each function as often as the blocks that call it. In a recursive cycle the calls from within are scaled so that the cycle comes back to itself with the chance 9/10, as a loop of 10 trips: a function that only calls itself runs 10 times as often as its calls from outside, and one that only another member calls runs as often as the calls bring it.

Code generation keeps the weights true to the lines it emits, so that they **conserve flow**: every line runs as often as the lines that go to it, and passes on as much (`codegen::conserve` checks it in the tests).

- **Branches.** The lines of one edge of a branch (its copies, its jump) weigh what the edge carries: its chance times how often the block's lines run.
- **Loop tests at the bottom** (G4). Each copy of a header's test is a node of its own in the flow: it takes the back edge it replaces, with the header's chances, and the header keeps only what enters the loop.
- **Jumps past a settled branch** (`destination`). A jump that skips a test its values decide sends all its flow to one side, where the test would have split it. When a function has any such jump or copy, its block frequencies are solved again along the edges as emitted (`analysis::frequency::solve`: the strongly connected parts in turn, each by elimination, which on the program's own graph gives exactly the frequencies above).
- **Traps.** `stop` (a stack that overflows) runs only as often as the jumps sure to reach it.
- **Tail duplication** (G10). A copy weighs what its jump carried, and each line of it as often as the copy gets that far: past a conditional jump, as often as the original falls through it, by the weights. The lines it copies lose that much, never below what they have left. A copy may end at another chosen jump, or two at each other's: their flows depend on each other, and are solved together. So the weighted count of the lines stays the estimate after any copy: a closed copy saves its jump, an open one its jump whenever it leaves early.

The tests of `codegen::conserve` and `codegen::post` hold these as invariants: the emitter's lines conserve flow for every example, bench program and the first 17 of `research/mindcode-bench` and every behavior test, at several speed levels and in every layout; a function that isn't recursive runs as often as its calls; each line a copy takes from keeps the rest; and copies at each other's jumps keep the flow. Three things are known to break it, and are left alone:

- **Recursion.** A recursive function's calls from within come to more than it runs by any finite count, so the first line of a recursive function is exempt, and a copy of its lines into a call site takes what there is.
- **The fall-through of a copy** is the next line's weight over the jump's, which is too much when something else jumps to the next line. Taking only what is sure to fall through was tried; it ran `8_primes` and `sieve` 3 instructions slower each, and is not used.
- **The other line rewrites** (G10: constant jumps, jump threading, unreachable and dead lines) drop or redirect jumps without moving weight; on the first attempt at each program they add about 290 failed checks, in 15 programs. Weights there are kept on labels, not on edges, so moving them would take the branch chances down to the MLOG lines. That was tried, with each jump keeping its chance and the weights solved again: for the final choice between programs alone, those of `research/mindcode-bench` ran 0.6% more instructions, and inside the beam search it took too long. One case is mended: the lines after a constant jump that is never taken run as often as the jump did, where nothing jumps to them. Without it, a loop whose laps are all copied left what follows it as rare as the way out of the loop.

The constants are fixed, not fitted to a benchmark. `mist-bench estimate` measures the estimate against the emulator's count of each line, on the examples, the bench's programs and those of `research/mindcode-bench` that end (162, with `@links` 36). The rules on values were worked out on half of the programs and checked on the other half:

| Mean over the programs | On shape alone | With values | Half not looked at, before and after |
|---|---|---|---|
| Instructions estimated, factor off either way | 8.50 | 2.37 | 8.60, 2.36 |
| Share of the time put on the wrong lines | 0.257 | 0.174 | 0.269, 0.195 |
| Rank correlation of estimate and count | +0.67 | +0.70 | +0.65, +0.67 |
| Error of a branch's chance | 0.210 | 0.142 | 0.220, 0.158 |

What is left are tests on what arrays hold, which the trial runs see, and on the world, which nothing tells.

On the programs as OPTIMIZE.md O21 to O26 leave them, which have fewer loops that are easy to tell, the four are 2.27, 0.200, +0.63 and 0.167 without trial runs, and 1.69, 0.118, +0.69 and 0.112 with them.

**Better guesses hardly made faster programs; trial runs do, a little.** When spreads came in, of the 162, 11 run fewer instructions than with the estimate on shape alone (`two-sum` 5.7% fewer, `08_primes` 3.5%) and 12 more (`roman-numerals` 10.6%, `priority-queue` 6.7%); without `lcm-range` the mean changes by less than 0.1%. `lcm-range` runs 384 instructions where it ran 75, because its copied lines no longer happen to fold to constants all the way, and in a `while true` 95% fewer than before. This agrees with an earlier trial, in which an oracle with each loop's real trips made no program faster. The estimate also has to be right for programs that aren't kept: one wrong about the jump tables of STORAGE.md §5.9 chooses the wrong program, though it is right about the one chosen.

With trial runs the 142 programs of `research/mindcode-bench` run 0.7% fewer instructions, 25 of them fewer and 7 more; with every branch's real chance they would run about as many. Nearly all of it comes from choosing better among programs that are finished anyway. With `@time` in the place of `@links`, which the runs know nothing of, 4 run fewer, none more, and the mean is 0.25% fewer. Before what follows from a made-up way was unknown too, 9 ran more, `n-queens` 18%. One input isn't enough: with `@links` as 10 alone, `run-length` ran 2.6 times as many.

## 7. Size and the instruction limit

**Decision G6: the program size is the number of lines, and it is checked last.**

- Each IR function's lines are counted, including the shared `stop` and the declarations (§8).
- More than 100 KB of code (`LogicBlock.maxByteLen`) is an error too, which only constant strings can reach. The program is first generated again without tail duplication.
- More than 1,000 lines is an error. It lists the functions by size, largest first, and for each function that was inlined, how many call sites it was inlined at and its size before inlining (DOCS §7.3, "If the program then exceeds…").
- The size report is part of the compiler's output in every case.

Inlining records `Program.inlined`: for each inlined function, its call sites and size.

---

## 8. Declarations of keyed names

Every name in `StorageInfo.declared` (STORAGE.md M5, and the keyed stack of CALLS.md C6) is declared with `draw triangle`, six names each.

**Decision G7: declarations go after the program by default.** An instruction that never runs still declares its names: the game names every operand of every line when it assembles the program (`LAssembler.var`, research/OPTIMIZER-RESEARCH.md), which settles STORAGE.md §8.3 from the game's source. So the declarations go after the program's last instruction, behind a label that weighs nothing (G11), where they never run and cost nothing on any run. A first-run block (MINDUSTRY.md §6) is kept only for what has to run once: held strings (§3.4), spanned tables (G9), and the constant stores of keyed arrays (STORAGE.md §5.3) when there are two or more, since the block's guard costs a line on every run. An option, `declare_unreached=False` (`--declare-first`), runs the declarations at the start of the program instead, before line 0 of the entry function, on the first run only, behind a `_decl` guard: later runs would draw the previous run's values.

**Decision G16: names other lines already name, and operands lines leave unused.** The game names every operand of every line when it loads a program, whether or not the line runs or reads that operand (DOCS §5.5). So, once the program's lines are final (after §6), a dedicated `draw triangle` is left out for each name another line already names, and the remaining names go first into operands that lines leave unused, written after the line's own operands: the two values of `jump … always`, the second operand of a unary `op` (`op floor r x kiln`), and what a `draw` leaves of its six (`draw clear r g b a b c`). Only the names left after that get triangles. Which lines count follows G7: A keyword, such as `battery` in `ulocate building battery …`, names no variable (`mlog::text::operands`).

- With the declarations first (`--declare-first`), only the lines every run starts with after the first-run block count: up to the first line a jump reaches, the first line other than a `set`, `op`, `draw` or jump, and including the first jump or write to `@counter`. They run on every run before any access, as the first-run triangles would. A line the MLOG rewrites (§6) made counts by its instruction, as the line it replaced would: `op mod graphite-press _v1 101` names `graphite-press` as `set graphite-press _v2` does. A keyed array's zero stores usually open the program, so its names need no triangle. None count when the first-run block writes a constant array by key (STORAGE.md §5.3), since that runs before them. When no triangle is left and the block holds nothing else, the block goes, `_decl` guard included: one instruction less per run.
- With the declarations after the program (the default), any line counts, as the triangles after the program do without running (STORAGE.md §8.3). The keyed stack (CALLS.md C6), whose names nothing stores by name, then puts most of its names in its jumps. A final `end` left alone by the removal is left out as G8 says.

`ulocate` and `uradar` write their unused operands in the middle (`ulocate building core true @copper …`), so a name can't go after the line; they aren't used. Nor, yet, are `ucontrol` and `control` with fewer arguments than their five: names are rarely left over in the programs that use them. The emulator reads a unary `op`'s first operand only (§9).

**Decision G9: the first run sets up what later runs read.** The first-run block sets each held constant string (§3.4) and writes each spanned array's table (STORAGE.md §5.4). It runs once, behind `_decl`, whether or not there are declarations. A program that needs neither has no block, unless G7 gives it one. Nothing checks the build of the game: Mist targets v8, build 160 or later, and older ones aren't supported.

A content name with a dash (`phase-fabric`) is written as it is (STORAGE.md §8.2). It isn't a valid name for the instruction layer's `Var`, so declarations, and accesses by a constant key (§3.2), use an operand of their own that accepts content names (`ContentName`).

---

## 9. Checking it

**An MLOG emulator** (`mist_vm::emulator`) runs the generated text: it parses each line and executes `set`, every `op`, `jump`, `select`, `print`, `printchar`, `format`, `packcolor`, `wait`, `end`, `stop`, `read` and `write` on memory blocks and `@this`, `lookup`, `sensor @name` and `@id`, `read` on a string, `draw` (which only declares) and writes to `@counter`. Variables exist only if their name appears as an operand (DOCS §5.5), memory blocks hold 64 or 512 numbers and give `null` outside them, and values are numbers, strings, content or `null`, as in MLOG: `true` is `1`.

One run of the program ends at the first `end`, at running past the last line, or at a `set @counter` beyond it: in MLOG all three start the program over.

**Linked processors** (`mist_vm::emulator::run_linked`): a program and its helper processors (CALLS.md C7, C8) run together tick by tick, as in game: each tick, the program and then each helper, in turn, runs as many lines as its kind does per tick (`Emulator(ipt=…)`: 2, 8 or 25, DOCS §6.1), each from its own instruction pointer. The emulator counts the ticks (`Emulator.ticks`), the measure placement aims to cut. A `wait` ends its processor's tick until its time is up, and takes one line in a run of one program on its own. A helper that stops stays stopped. Each helper's variables are what the program's `read` and `write` reach under the helper's block name; a write reaches only a variable the helper's program names, as in game (DOCS §5.5). A helper starts over whenever it ends, and the run ends when the program's does.

The behavior tests compile every program through every stage, with each storage configuration, run the text in the emulator, and compare it with the reference interpreter's run of **the same planned program** with static frames (CALLS.md §7). The comparison is exact, overflow stops included; CALLS.md's tests already compare that run with the program before optimization. The interpreter prints a `bool` as `1` or `0` and an enum as its index for this comparison, as MLOG would (§10), and the emulator gives the built-ins the interpreter's stand-ins (`1` for a number, `"<name>"` otherwise). Step counts differ between the two, so when the interpreter's run times out, one output need only be a prefix of the other.

The emulator's arithmetic is the interpreter's (`mlog::arithmetic::evaluate`), so these tests check code generation, not the model of MLOG arithmetic. `crates/mist-vm/tests/game.rs` checks that model against results recorded from the game's own `LExecutor`. What still differs from the game: the last digit of `sin`, `tan`, `log` and `pow`, where Java's math library rounds differently, and everything the world model stands in for (MINDUSTRY.md §5.1). With the option `buffers` the text and draw buffers lose what doesn't fit, as in game; by default they keep it, so that a test sees everything printed.

A **wait for a helper processor** (CALLS.md C7), the IR's `remote.wait(p, stops)`, is two lines: `read _t0 p "mistcall"` and `jump` back to it while `_t0` is greater than 0; with `stops`, when the function may stop, a third, `jump` to the stop when `_t0` is less than 0. Its weight (G11) is one pass: how long the helper takes isn't known. A helper program whose functions may stop sets its `mistcall` to -1 before its `stop`.

### 9.1 In-game tests

- **Return addresses**: a `set @counter` to a line number set by `set`: confirm it continues at that line, and `set @counter` past the last line starts the program over.

### 9.2 As built

- The tests run every program of the behavior and IR suites through ten storage setups (those of `configs` in `crates/mist/tests/suite/storage.rs` and a `--stack bank1` setup) and compare the emulator with the reference run. Breaking the parallel copy, the order of a `restore` or one branch condition makes them fail.
- A `copy_array` from an array into itself can't arise, because the checker doesn't let a sub-array be moved out of an array. Code generation asserts it.
- The `mist` command runs the whole pipeline (`mist::compile`): `mist file.mist [-o out.mlog] [--memory cell1 …] [--stack bank1] [--pack] [--prefer-size] [--tables full|hybrid|both] [--declare-first] [--no-speed-trades] [--unsafe] [--report] [--color auto|always|never]`. It compiles at the fastest speed level that fits (DECISIONS.md V8). With helper processors, each helper's program goes to `out.<processorN>.mlog`, or on standard output after a `# processorN: a <kind> processor` line (CALLS.md C8).
- `mist-bench bench` compiles the examples and the programs in `bench/`, runs them in the emulator, and prints each one's lines and instructions executed, checked against the reference interpreter; `--compare FILE` shows the change from a saved run, `--size` compiles without speed trades.
- The report lists lines per function and inlining, then the resources: memory blocks for arrays, content categories for keyed arrays, keyed names declared, and where the stack is and how many slots it has.
- A test runs each program twice in the emulator without resetting variables, as MLOG starts over at `end`, and requires the second run to print what the first did: `_sp` is back at 0 and nothing else carries over.
- String literals use the escapes `\"`, `\\` and `\n`, which GRAMMAR.md D3 records as confirmed in game.
- The report estimates the instructions each function executes per run of the program, each line weighed by how often it runs (G11).

---

## 10. Summary of decisions

| #  | Topic                 | Decision                                                                     |
|----|-----------------------|------------------------------------------------------------------------------|
| G1 | Labels                | Instructions refer to labels, all resolved to line numbers; none emitted     |
| G2 | Operands              | `bool` as 1/0, enums as index, plain-decimal number literals, those past 2⁶³ with an exponent |
| G3 | Instructions          | A fixed MLOG sequence per IR instruction; `slot`/`address`/`key` emit nothing; a constant string's read checks its index with one jump |
| G4 | Layout                | Entry function first, only reachable functions, blocks in reverse postorder, also with those of each loop together, fall-through jumps left out, loop tests copied to the bottom when the estimate says that runs fewer instructions; three or more tests of one value become a `read @counter`, the arm for values past the string right after it (confirmed in game) |
| G5 | Copies                | Parallel copies, cycles broken through a temporary; temporaries per instruction |
| G6 | Size                  | Lines counted; over 1,000 is an error listing functions and inlining, and so is more than 100 KB of code |
| G7 | Declarations          | `draw triangle` after the program, where it never runs (STORAGE.md §8.3, settled by the game's source); a first-run block only for what must run once; `--declare-first` runs them at the start, first run only |
| G16 | Declarations in place | No triangle for a name another line names, then names in operands a line leaves unused (`jump … always`, unary `op`, `draw`); with declarations first, only the lines that open every run count, and an empty first-run block goes |
| G17 | `select` | A jump whose two ways only set variables becomes a `select` for each, when neither way gets longer, where the estimate says it pays; the same value both ways is a `set` |
| G18 | The stack pointer | Moved only when the next slot used is another, by one instruction; at slot 0 at the start of a block with several ways in |
| G8 | Final `end`           | Left out, jumps to it go to line 0, unless something already jumps to line 0 |
| G9 | First-run setup | Held strings are set and spanned tables written once, behind `_decl`; the build of the game isn't checked |
| G10 | MLOG optimization    | Constants (content at constant indices to its keyed name), unreachable and dead lines, copy propagation (also past jumps, for a temporary whose every write is one copy), built-ins and exposed variables in place, fusion (into an exposed variable from the next line only), values computed in the variable or element they are copied to, operations and tests made once in a straight run, constant bitwise chains on packed words, print merging (`format` on build 160, also for strings chosen among constants), wait merging, jump threading and inversion, return addresses threaded through jumps, values known across calls not set again, tail duplication within the limit (also up to a join's one reader of an edge copy), chosen by a beam search 4 states wide (at least 3) |
| G11 | Frequency estimate   | Branch chances from guessed spreads of values, loops run on their means (10 laps where that tells nothing), and three trial runs of the program with `@links` as 5, 10 and 20; block and function frequencies; weights conserve flow through branches, rotated tests, settled jumps and tail duplication, checked by the tests of `codegen::conserve` |
| G14 | Call frames in loops | A `set` of a variable nothing else the loop runs writes (its calls included), to a value that doesn't change, on every pass, moves to a preheader once, before tail duplication: a call's arguments and return address |

Printing a `bool` as `1`/`0` and an enum as its index is how MLOG prints them; IR.md I2 leaves the choice to code generation. The text goes to a message block with `print_flush` (MINDUSTRY.md §2.1).
