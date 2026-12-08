# Code Generation

This document specifies how Mist turns the IR into MLOG text (DOCS §7.1 steps 10–12, §7.4; TODO §9). It comes after storage selection (STORAGE.md) and call planning (CALLS.md): every array has a layout, every value has a name (STORAGE.md M7), every function has a strategy, and every re-entering call has its `save` and `restore`. Nothing optimizes after this point.

---

## 1. Input and output

Code generation takes a program after `plan_calls` and returns MLOG text: one instruction per line, every jump target a line number, at most 1,000 lines (DOCS §6.1). It also returns a size report (§7).

**Decision G1: a list of instructions with labels, resolved to line numbers at the end.** Code is generated as a list of MLOG instructions from the instruction layer (`mist.instructions`) and label definitions. Jumps and return addresses refer to labels. After layout, each label gets the line number of the instruction that follows it, and every reference becomes that number. MLOG reads `name:` labels in jumps, but a return address must be a number stored with `set` (DOCS §7.3), so every label is resolved the same way and none is emitted.

---

## 2. Values and operands

**Decision G2: operands.**

| IR operand                      | MLOG                                                                  |
|---------------------------------|-----------------------------------------------------------------------|
| a value                         | its name (STORAGE.md M7)                                              |
| a `number` constant             | a number literal (§2.1)                                               |
| a `bool` constant               | `1` or `0` (IR.md I2)                                                 |
| an enum constant                | its variant index (IR.md I2)                                          |
| a `str` constant                | a string literal                                                      |
| a content or team constant      | `@copper`, `@sharded`, …                                              |
| `undef`                         | `null`; a copy of `undef` emits nothing                               |

An element reference (`elemref`) is never an operand of an MLOG instruction: a `load` or `store` reads what made it (§3.2).

### 2.1 Number literals

DOCS §5.5 records that a literal MLOG can't parse silently becomes a variable name that reads as `null`. So only two forms are emitted:

- an integer of magnitude at most 2⁵³, written in digits, and
- any other finite number in plain decimal notation, shortest round-trip, no exponent (`0.1`, `2.5`).

A constant of magnitude 2⁶³ or more (as `1e20` is) is **rejected**, naming the constant: in digits it can't be read as a number (DOCS §5.5's own example, −2⁶³, isn't), and an exponent form is unconfirmed. Folding can produce one; as built, such a program fails to compile with that error, until the in-game test of §9.1 settles which forms MLOG reads. None of the test programs needs one.

### 2.2 Reserved names

Generated names all start with `_` (STORAGE.md M7), and no content name does. Code generation adds:

| Name       | Holds                                                    |
|------------|----------------------------------------------------------|
| `_ret<n>`  | The return address of function `n`                      |
| `_r<k>`    | Result `k` of whichever function returned last (CALLS.md C4) |
| `_sp`      | The stack pointer                                        |
| `_t<k>`    | A temporary inside one IR instruction's code (§6)        |

`_v<k>` and `_a<n>_<k>` (STORAGE.md M7) don't clash with these, and labels (`_l…`) are never emitted.

---

## 3. Instructions

**Decision G3: each IR instruction becomes a fixed sequence of MLOG instructions.**

| IR                                   | MLOG                                                         |
|--------------------------------------|--------------------------------------------------------------|
| `v = copy x`                         | `set v x`, nothing if `v` and `x` have the same name         |
| `v = op x, y`                        | `op <kind> v x y`                                            |
| `v = neg x`                          | `op sub v 0 x`                                               |
| `v = lnot x` (a `bool`)              | `op equal v x 0`                                             |
| `v = not x` (bitwise)                | `op not v x 0`                                               |
| `check i, N`                         | §3.1                                                         |
| `slot`, `address`, `key`             | nothing: the `load` or `store` that uses it emits the access |
| `v = load e`, `store e, x`           | §3.2                                                         |
| `copy_array`                         | §3.3                                                         |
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

A side is left out only when the index's range proves it passes. A constant index that inlining made out of range (STORAGE.md M3) keeps its failing side. `null` passes as `0`, as in `read`.

### 3.2 Loads and stores

| Element made by          | `v = load e`             | `store e, x`              |
|--------------------------|--------------------------|---------------------------|
| `slot a, k`              | `set v _a<n>_<k>`        | `set _a<n>_<k> x`         |
| `address cell1, o`       | `read v cell1 o`         | `write x cell1 o`         |
| `key s`                  | `read v @this s`         | `write x @this s`         |

The offset or key is read when the `load` or `store` runs, as the interpreter models it (STORAGE.md §7.1), and names keep it live until then.

### 3.3 Whole-array copies

`copy_array dst[i…], src[j…]` copies the `n` elements of the selected sub-arrays one by one, unrolled: one `set` for a scalarized source or destination, a `read` and a `write` through a temporary otherwise. A run-time leading index is linearized once into a temporary, as for an `elem` (STORAGE.md M3), and each element adds its constant offset; a keyed element needs its own `lookup` and `sensor`. The source is read in full before the destination is written when the two arrays share storage.

---

## 4. Control flow

**Decision G4: blocks in reverse postorder, falling through where possible.**

- The entry function comes first, at line 0, then the other functions in order. **Only functions reachable from the entry in the call graph are emitted** and counted: a function that is never called, or only called by one that never is, emits nothing (CALLS.md §3 leaves its removal to code generation). Within a function, blocks are laid out in reverse postorder of the control-flow graph.
- `jump b(args)` emits the copies of its edge (§6) and then `jump <b> always`, left out when `b` is the next block laid out.
- `branch cmp x, y ? b1 : b2` emits `jump <b1> cmp x y`, then the `otherwise` edge as for `jump`. An edge that needs copies gets its own few lines: when only `b1`'s edge has copies, the condition is negated so that the copies are on the fall-through side; when both have, the `then` edge jumps to its copies, placed after the `otherwise` edge's jump.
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
- **A function's entry** is its first block's label. Its parameters are its own names, so the callee needs no code to receive them.
- **`return x…`** emits `set _r<k> x` for each scalar and `set @counter _ret<n>`.

---

## 5. The stack

`save` and `restore` use the stack of CALLS.md C6. The stack pointer `_sp` counts the slots in use. It starts at `0`: a variable that was never set reads as `0`, and every `restore` undoes its `save`, so `_sp` is `0` again whenever the program reaches `end` and MLOG starts it over.

**Memory stack** (`--stack cell1`), for `save v1, …, vn, @ret` with `s` slots:

```mlog
jump <stop> greaterThan _sp <capacity - s>
write v1 cell1 _sp
op add _sp _sp 1
…                                  ; the same for each value, then _ret<n>
```

and `restore` the reverse, `op sub _sp _sp 1` then `read`, last value first.

**Keyed stack**: each `write` and `read` goes through `@this`, with its key made by `lookup <category> _t0 _sp` and `sensor _t0 _t0 @name`.

The overflow check is the one jump before each `save`. No depth bound is proved yet (CALLS.md §6).

---

## 6. Copies and temporaries

**Decision G5: copies on an edge or into a callee are one parallel copy.** The targets are distinct names, and the sources are read before any target is written: copies are ordered so that a target is written only after every copy that reads it, and a cycle (`a ← b`, `b ← a`) is broken through a temporary. A copy whose source and target have the same name disappears; coalescing (STORAGE.md M7) makes most of them do so.

**Temporaries** (`_t<k>`) live only within the code of one IR instruction, or one parallel copy. No call happens inside one, so every function can use the same few.

---

## 7. Size and the instruction limit

**Decision G6: the program size is the number of lines, and it is checked last.**

- Each IR function's lines are counted, including the shared `stop` and the declarations (§8).
- More than 1,000 lines is an error. It lists the functions by size, largest first, and for each function that was inlined, how many call sites it was inlined at and its size before inlining (DOCS §7.3, "If the program then exceeds…").
- The size report is part of the compiler's output in every case.

Inlining records `Program.inlined`: for each inlined function, its call sites and size.

---

## 8. Declarations of keyed names

Every name in `StorageInfo.declared` (STORAGE.md M5, and the keyed stack of CALLS.md C6) is declared with `draw triangle`, six names each.

**Decision G7: declarations come first by default.** Until STORAGE.md §8.3 confirms that an instruction that never runs still declares its names, the declarations run at the start of the program, before line 0 of the entry function. They run on the first run only, behind a `_decl` guard (MINDUSTRY.md §6): later runs would draw the previous run's values. An option, `declare_unreached`, puts them after the program's last instruction instead, where they never run.

A content name with a dash (`phase-fabric`) is written as it is (STORAGE.md §8.2). It isn't a valid name for the instruction layer's `Var`, so declarations use an operand of their own that accepts content names; a constant key is a string literal and needs nothing special.

---

## 9. Checking it

**An MLOG emulator** (`mist.codegen.emulate`) runs the generated text: it parses each line and executes `set`, `op`, `jump`, `print`, `end`, `stop`, `read` and `write` on memory blocks and `@this`, `lookup`, `sensor @name`, `draw` (which only declares) and writes to `@counter`. Variables exist only if their name appears as an operand (DOCS §5.5), memory blocks hold 64 or 512 numbers, and values are numbers, strings, content or `null`, as in MLOG: `true` is `1`.

One run of the program ends at the first `end`, at running past the last line, or at a `set @counter` beyond it: in MLOG all three start the program over.

The behavior tests compile every program through every stage, with each storage configuration, run the text in the emulator, and compare it with the reference interpreter's run of **the same planned program** with static frames (CALLS.md §7). The comparison is exact, overflow stops included; CALLS.md's tests already compare that run with the program before optimization. The interpreter prints a `bool` as `1` or `0` and an enum as its index for this comparison, as MLOG would (§10), and the emulator gives the built-ins the interpreter's stand-ins (`1` for a number, `"<name>"` otherwise). Step counts differ between the two, so when the interpreter's run times out, one output need only be a prefix of the other.

The emulator's arithmetic is the interpreter's (`mist.ir.interp.evaluate`), so these tests check code generation, not the model of MLOG arithmetic.

### 9.1 In-game tests

- **Number literals** (§2.1): `set x 1e3`, `set x 100000000000000000000`, `set x 0.0000001`: which read as numbers?
- **Return addresses**: a `set @counter` to a line number set by `set`: confirm it continues at that line, and `set @counter` past the last line starts the program over.

### 9.2 As built

- The tests run every program of the behavior and IR suites through all six storage setups (the five of STORAGE.md's tests and a `--stack bank1` setup with memory keeping `null`) and compare the emulator with the reference run. Breaking the parallel copy, the order of a `restore` or one branch condition makes them fail.
- A `copy_array` from an array into itself can't arise, because the checker doesn't let a sub-array be moved out of an array. Code generation asserts it.
- The `mist` command runs the whole pipeline (`mist.compiler.compile_source`): `mist file.mist [-o out.mlog] [--memory cell1 …] [--stack bank1] [--memory-keeps-null] [--declare-unreached] [--report]`.
- The report lists lines per function and inlining, then the resources: memory blocks for arrays, content categories for keyed arrays, keyed names declared, and where the stack is and how many slots it has.
- A test runs each program twice in the emulator without resetting variables, as MLOG starts over at `end`, and requires the second run to print what the first did: `_sp` is back at 0 and nothing else carries over.
- String literals use the escapes `\"`, `\\` and `\n`, which GRAMMAR.md D3 records as confirmed in game.
- The report estimates the instructions each function executes per call, weighting each line by `10^d` at loop depth `d`, as STORAGE.md M6 weighs accesses. It doesn't follow calls or know trip counts.

---

## 10. Decisions to review

| #  | Topic                 | Decision                                                                     |
|----|-----------------------|------------------------------------------------------------------------------|
| G1 | Labels                | Instructions refer to labels, all resolved to line numbers; none emitted     |
| G2 | Operands              | `bool` as 1/0, enums as index, plain-decimal number literals, large ones rejected |
| G3 | Instructions          | A fixed MLOG sequence per IR instruction; `slot`/`address`/`key` emit nothing |
| G4 | Layout                | Entry function first, only reachable functions, blocks in reverse postorder, fall-through jumps left out |
| G5 | Copies                | Parallel copies, cycles broken through a temporary; temporaries per instruction |
| G6 | Size                  | Lines counted; over 1,000 is an error listing functions and inlining         |
| G7 | Declarations          | `draw triangle` at the start until STORAGE.md §8.3 is confirmed, first run only |
| G8 | Final `end`           | Left out, jumps to it go to line 0, unless something already jumps to line 0 |

Printing a `bool` as `1`/`0` and an enum as its index is how MLOG prints them; IR.md I2 leaves the choice to TODO §10, which may lower `print` differently. v1 has no `printflush` either (TODO §10), so in the game the text buffer a program prints into is never shown.
