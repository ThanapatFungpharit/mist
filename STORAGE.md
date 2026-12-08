# Mist — Storage Model

This document specifies storage selection (TODO §7, DOCS.md §5 and §8.3): where each array lives in MLOG, how an element access becomes MLOG operands, and how IR values get MLOG variable names. It runs after optimization (OPTIMIZE.md) and before call lowering (DOCS §7.3) and code generation.

DOCS.md stays the source of truth for intent. Where it leaves something open, this document proposes a default marked **Decision M*n***. All decisions are listed in §9 for review. Facts about MLOG that the design depends on but that haven't been confirmed in game are collected in §8, each with a test program. They are proposals until the passes are built on them.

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

- A parameter that only ever receives **one** array, at every call site, takes that array's layout. The callee then reads and writes the caller's storage directly. This is the common case.
- A parameter that receives **several** arrays gets storage of its own. Each call copies the argument in before the call, and copies it back after the call only if the callee's summary says it may write that parameter (OPTIMIZE.md O6). This is DOCS §7.3's copy-in/copy-out for arrays.
- **Returned arrays** go through one **result array** per array result of the function, with its own storage. `return a` copies `a` into the result array, unless `a` is the only array the function ever returns, in which case `a` itself is the result array. The caller copies the result array into its destination, which M1 then usually merges away.
- An array local to a **recursive** function (one on a call-graph cycle) gets static storage like any other; call planning saves it on the stack around each re-entering call it outlives (CALLS.md §6). A recursive function whose array parameter receives different arrays is an error: the copy-in for an inner call would overwrite the parameter of the calls still active. Passing the parameter on to itself is fine, since that shares its layout.

Storage is static: an array local to a non-recursive function keeps its storage between calls, like the function's static frame (DOCS §7.3). This is safe because definite assignment (SEMANTICS S10) means every element is written before it is read.

---

## 4. Element access after selection

**Decision M3: `elem` is replaced by one of four instructions.**

| Instruction                  | Meaning                                                            |
|------------------------------|--------------------------------------------------------------------|
| `check i, N`                 | Stop the program unless `0 ≤ trunc(i) < N` (IR.md §4.2)            |
| `e = slot a, k`              | Element `k` of a scalarized array: its own variable                |
| `e = address cell1, o`       | Number `o` of memory block `cell1`                                 |
| `e = key s`                  | The processor variable named by the string `s`                     |

`load e` and `store e, v` stay as they are; code generation emits `set`, `read` or `write` from what defines `e`.

- **Bounds checks.** A checked `elem` (one range analysis didn't prove, OPTIMIZE.md O10) is preceded by a `check` per index. Code generation emits each as two `jump`s around a `stop`.
- **Truncation.** Each index is truncated toward zero before it is combined with anything: `op or i 0` truncates exactly like the index of `read`, `write` and `lookup` (OPTIMIZE.md §2: bitwise operands are truncated toward zero). It is left out when range analysis shows the index is an integer. `idiv` and floor are not used: they differ from truncation on `(-1, 0)`, which passes the bounds check.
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
- Only arrays of `number`, `bool` or enum elements can go in memory (DOCS §5.4). `bool` is stored as 1 or 0 and an enum as its variant index, as code generation encodes them anyway (IR.md I2).
- **Until §8.4 is confirmed**, a `number` array goes in memory only if every value stored in it is provably not `null`: a constant, or a value with a range (OPTIMIZE.md O10), or a copy from an array that meets the same rule. Otherwise a `null` stored and read back might come back as `0`, and the load and store elimination of OPTIMIZE.md O5 would already have assumed it doesn't.

### 5.3 Dynamically keyed variables

**Decision M5: keyed arrays use content names from a table of the target game version.**

- **Content tables.** For each `lookup` category (`item`, `liquid`, `block`, `unit`), a table lists the content names in `lookup` order. Tables live in `src/mist/storage/content/<version>.json`, one per game version, and the version is a compiler option (DOCS §5.5: "from the target game version rather than hard-coding it"). A category without a table can't be used.
- **Keys.** Element `i` of an array is the content at index `k·i + j` of its category, where `k` arrays share the category and this array is the `j`-th (DOCS §5.5, "Sharing a category between arrays"). For a constant index the key is the content's name as a string constant. For a run-time index, it is:

  ```text
  c = lookup item, k·trunc(i) + j      ; mindustry lookup, effect pure
  s = sensor c, @name                  ; mindustry sensor, effect pure
  e = key s
  ```

  Both operations are `pure`, so global value numbering computes a key once, and dynamic-key reuse (OPTIMIZE.md §4.3) carries over to them.
- **Capacity.** An array of `N` elements fits a category of `C` entries shared by `k` arrays when `N ≤ ⌊C / k⌋`.
- **Assigning categories.** Keyed arrays are placed largest first, each in the category with the most room left. Sharing is only used when there are more keyed arrays than categories, because it adds up to two instructions per run-time access.
- **Declarations.** Every name an array can reach is declared, six per `draw triangle` (DOCS §5.5). Code generation places the declarations **after the program's last instruction**, where they never run, if §8.3 confirms that this declares them. Otherwise they run once at the start of the program; a triangle whose corners are all `null` reads as `(0, 0)` three times and has no area, but it takes a place in the draw buffer, so the cost model counts it.
- **Names.** A content name is used as a processor variable name exactly as `sensor @name` gives it, dashes included (`phase-fabric`), if §8.2 confirms it works as a key.

Keyed arrays can hold any value: numbers, `null`, strings, units and buildings.

---

## 6. Choosing a strategy

**Decision M6: compare the instruction count first, then the instructions executed.**

DOCS §8.1 puts the 1,000-instruction limit first. Each candidate strategy of a group is costed as a pair, compared in order:

1. **Program size:** declarations (`⌈n/6⌉` `draw`s for keyed storage), the index arithmetic of every access (truncation, linearizing, base offsets, sharing, `lookup` and `sensor`), one instruction per `load` or `store`, and two per element copied.
2. **Instructions executed:** the same counts, each weighted by `10^d` for an access at loop depth `d`.

Eligibility comes first: scalarized only with constant indices (§5.1), memory only with a block of room and an eligible element type (§5.2), keyed only within a category's capacity (§5.3). When none fits, compilation fails, naming the array and why each strategy was ruled out.

As built, an array chosen for memory that doesn't fit the room left in the blocks (packing is largest first, first fit) falls back to keyed storage, or fails if it can't be keyed. A test-only option, `prefer`, forces a strategy wherever it is possible, so every program is also run through the strategies the cost model wouldn't pick.

In practice, scalarized storage wins whenever it is possible. Memory and keyed storage cost the same per access, except that a keyed run-time access also needs `lookup` and `sensor`, so memory wins when a block has room. The cost model is still run, so a later strategy, or a better count, slots in without changing the rule.

---

## 7. Variable names

DOCS §5.1: source names are never emitted, and storage is reused where safe.

**Decision M7: generated names, reused within a function.**

- **Names** have the form `_v7`: an underscore, `v` and a slot number. No content name starts with `_`, so no generated name can be a key of a keyed array (DOCS §5.5); no MLOG built-in does either (they start with `@`); and none reads as a number. Scalarized array elements are named `_a2_5`, for element 5 of array 2.
- **Reuse.** Within a function, two SSA values share a name when they are never live at the same time. Values are named in a walk of the dominator tree, each taking the lowest slot not held by a value live at its definition. In SSA this is an optimal coloring of the interference graph, so it uses as few names as the most values live at once.
- **Coalescing.** A block parameter prefers the name of its incoming arguments, and an argument the name of the parameter it is passed to, so the `set` that leaving SSA puts on the edge disappears (IR.md I1). This is a preference: code generation still emits the copies an edge needs, as one parallel copy.
- Element references (`elemref` values) get no name. What a `load` or `store` reads at run time is the offset or key operand of the `address` or `key` instruction, which is an ordinary value.
- **Across functions** two functions share slots when neither can be active while the other runs: neither can be reached from the other in the call graph. Each function's slots start above those of every function that can be active with it, callers placed before callees, and the functions of a recursive cycle one after another, since each can be active with the others. With static frames (CALLS.md §7) the interpreter checks this, as every value lives in its named variable shared by the whole program.

### 7.1 Checking it

The reference interpreter (IR.md §8) runs the program after storage selection on a model of MLOG storage: processor variables shared by every function, memory blocks of fixed capacity holding numbers (`bool` and enum values encoded, `null` refused), and keyed variables that only exist if their name is declared, so a write to any other name is lost and a read gives `null`. It can also keep every value in the variable it is named (M7), so a name shared by two live values changes what the program prints. As in MLOG, a `load` or `store` reads the offset or key from its variable when it runs, not when the `address` or `key` was made, so a name reused too early for an offset or key is caught too. The tests run every program through each strategy, and with names, and require the same output as before optimization.

---

## 8. Unconfirmed: test in game

The decisions above rest on these behaviors. Each can be checked with one program; the result decides the decision named.

### 8.1 `lookup` order and names (M5)

**Confirmed for a v8 build.** The default table, `content/v8.json`, was read in game with the program below, for all four categories: `item` has 20 names, `liquid` 11, `unit` 56 and `block` 262. The game build is still to be named: the file is called `v8` until it is. The seeded `146.json` stays as it was, unconfirmed. Against the real data it had two extra items (`fissile-matter`, `dormant-cyst`), its liquids were out of order, and it had no blocks or units. The checker's constants (`constants.json`) now follow the v8 table, and they include the blocks.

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

### 8.4 `null` in a Memory Cell (M4)

```mlog
op div x 1 0
write x cell1 0
read r cell1 0
print r
printflush message1
```

`null` means memory keeps `null`, and the non-`null` rule of §5.2 can go. `0` means the rule stays.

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

---

## 9. Decisions to review

| #  | Topic              | Proposal                                                                     |
|----|--------------------|------------------------------------------------------------------------------|
| M1 | Array moves        | Merge `dst` into `src` when `dst` is unused before the copy and `src` after it; retarget a temporary built only to be copied into a sub-array |
| M2 | Arrays across calls | A parameter receiving one array shares its layout; otherwise copy in, and copy out if the callee writes it; one result array per array result; arrays local to recursive functions are saved by call planning |
| M3 | Element access     | `check`, `slot`, `address`, `key` replace `elem`; indices truncated with `or i 0` unless proven integers; constant indices fold |
| M4 | Memory blocks      | Named by `--memory`; capacity from the name; arrays packed at base offsets; numbers, bools and enums only; non-`null` values only until §8.4 |
| M5 | Keyed storage      | Content tables per game version; `k·i + j` sharing only when categories run out; declarations after the last instruction if §8.3 allows |
| M6 | Cost model         | Program size first, then executed instructions weighted by loop depth; fail with reasons when nothing fits |
| M7 | Names              | `_v<slot>`; SSA values share a slot when never live together; coalescing as a preference; functions that can't be active together share slots |
