# Mist — Intermediate Representation

This document specifies the intermediate representation (DOCS.md §7.2): what the checked AST is lowered to, what the optimizer (OPTIMIZE.md) works on, and what storage selection (STORAGE.md), call lowering (CALLS.md) and code generation (CODEGEN.md) consume.

Each design choice is a numbered **Decision I*n***, which the code cites. §9 lists them.

---

## 1. What the IR has to keep open

Three later stages make choices the IR must not make for them:

- **Call strategy** (DOCS §7.1 step 9) is chosen *after* optimization. The IR has an abstract call, never a jump to a return address or a stack push.
- **Array storage** (STORAGE.md) is chosen after optimization too. At IR time an array could become separate variables, a memory block or dynamically keyed variables (DOCS §5.5), so element access is abstract.
- **MLOG names** (DOCS §5.1) are generated at the end. The IR identifies values by object identity, never by source name, so two shadowed bindings named `x` are distinct.

---

## 2. Shape

**Decision I1: a control-flow graph in SSA form, with block parameters.**

- A function is a list of **basic blocks**. Each block is a list of instructions ending in exactly one **terminator** (§5).
- Scalar values are in **static single assignment** form: each IR value is defined exactly once. A source variable that is assigned several times becomes several IR values.
- Where control flow merges, a block takes **parameters** instead of phi nodes. A jump passes arguments: `jump loop(i1, sum1)`. This is the phi-free form used by Cranelift and MLIR. It reads the same as phis but keeps each block self-contained.
- SSA is built **during lowering**, with the on-the-fly algorithm of Braun et al. (2013). It needs no dominance frontiers and fits a direct walk over the AST. Its lookup of a variable through the blocks before it, recursive in the paper, keeps its own stack of pending reads, so a long chain of blocks can't overflow the stack (GRAMMAR.md D16).

Why SSA rather than mutable variables, as MLOG has:

- Every pass of OPTIMIZE.md is simpler on SSA. Constant and copy propagation become a walk over definitions. Common subexpressions are found by value numbering. Range analysis (§7) attaches a range to a value once, instead of per program point.
- The cost is leaving SSA before code generation: a block argument becomes a `set` on each incoming edge. Most of those copies disappear when the argument and parameter are given the same MLOG variable (coalescing), which code generation needs anyway to reuse variables (DOCS §5.1).

Array elements are not SSA values. They live in arrays (§4) and are read and written by instructions, as memory is.

---

## 3. Values

**Decision I2: IR values keep their source types.** Every IR value has the Mist scalar type it had in the checker: `number`, `bool`, `str`, an enum, `Item`, `Liquid`, `UnitType`, `Block`, `Team`, `Unit` or `Building`. Lowering does not turn `bool` or enums into numbers.

- Passes can rely on what the type says. A `bool` is known to be true or false, and an enum value is known to be one of its variants. A pass doesn't have to recover that from range metadata.
- `print` still knows what it is printing. Whether `print(true)` shows `true` or `1`, or an enum shows its name or its index, is decided when code is generated (CODEGEN.md §10), not forced here.
- **Numeric encoding happens at the end.** MLOG has only numbers for these, so code generation, and storage selection where it needs to know what fits in a memory block (DOCS §5.4), encode them as follows:

  | Mist type      | MLOG value                    | Fits in a memory block |
  |----------------|-------------------------------|------------------------|
  | `number`       | number                        | yes                    |
  | `bool`         | 1 or 0                        | yes, once encoded      |
  | enum           | the variant's number, from 0 unless given (SEMANTICS.md S25) | yes, once encoded      |
  | `str`          | string                        | no                     |
  | content, team  | content or team reference     | no                     |
  | `Unit`, `Building` | reference or `null`       | no                     |

  Until then, operations on `bool` and enum values are typed: `not`, `and`, `or` on `bool` (`lnot`, `land`, `lor`; lowering branches for `and` and `or`, and OPTIMIZE.md O18 turns a branch into `land` or `lor` where that is cheaper); `equal` on any equatable type (SEMANTICS S5); comparisons and arithmetic on `number` only. `number v` gives the number that stands for a `bool` or an enum value, which is a `set`, and usually none at all. An optimization that wants an encoded form, such as using a `bool` directly as a number, runs after the encoding step.
- `()` has no representation. A `()`-typed expression produces no value.

**Decision I3: structs are split into fields during lowering.** A struct-typed binding becomes one value per field, recursively, so `Q { p: P { a, b }, c }` is three scalars. Field access then costs nothing at run time, a move is a set of copies that copy propagation removes, and §7.3's "one variable per field" calling convention falls out directly.

**Operands.** An instruction operand is either:

- a **constant**: a number, a string, a `bool`, an enum variant, a content or team constant (`@copper`), or one of the built-ins that can't change while the processor runs (`@this`, `@thisx`, `@thisy`, `@ipt`, `@mapw`, `@maph`, `@blockCount`, `@unitCount`, `@itemCount`, `@liquidCount`); the math constants (`@pi`, `@e`, `@degToRad`, `@radToDeg`) are numbers; or
- an **SSA value**; or
- `undef`, where a block parameter has an incoming path on which the source assigned nothing, and for the values of an enum's other variants (SEMANTICS.md S33). Definite assignment (SEMANTICS S10) and patterns guarantee that no result of the program depends on an `undef`. A pass may still compute with one, before the test that rules it out, so a range says nothing about a value made of one.

---

## 4. Arrays and element access

**Decision I4: arrays are abstract objects, accessed through a selected element.**

- Each array-typed binding, temporary or parameter becomes an **array object** with an element type (an IR scalar type) and one or more dimensions. Array objects are not SSA values. They are storage, read and written by instructions.
- An array of structs becomes one array per field, all of the same length. An array of arrays becomes one **multi-dimensional** array: `Array<Array<T, M>, N>` has dimensions `(N, M)`, and `a[i][j]` is `elem a, i, j`, with one index per dimension. Keeping the indices separate lets each one be truncated and bounds-checked on its own (§4.2), so `a[0][M]` can't silently reach `a[1][0]`. Storage selection linearizes them to `i·M + j`.
- A sub-array such as `a[i]` (fewer indices than dimensions) is not an element. It can only be copied whole, with `copy_array` (§4.3), as in `a[i] = row;`. `elem` always takes one index per dimension.

Element access is split into **selecting** an element and **using** it:

```text
e = elem a, i        ; select element i of array a: one logical operation
v = load e           ; read it
store e, v2          ; write it
```

`elem` is the "one logical operation" of DOCS §5.5 ("Important indexing detail"). Its result, an **element reference**, is an SSA value that names one element. It captures the index when it runs, so a later change to `i` can't make `load e` or `store e` reach the next element. It is the only kind of address in the IR before storage selection.

Storage selection (STORAGE.md) later rewrites each `elem` for the array's chosen strategy, without changing the `load` and `store` that use it:

| Strategy              | `elem a, i` becomes                                                        |
|-----------------------|----------------------------------------------------------------------------|
| Separate variables    | The element's own variable, when `i` is a constant                         |
| Memory Cell or Bank   | A **memory address**: block plus a numeric offset (`b + i`) |
| Dynamically keyed     | A **dynamic key**: `lookup` then `sensor @name`, computed once            |

STORAGE.md M3 specifies the result: `elem` becomes a `check` per unproven index and a `slot`, `address` or `key`.

So one `elem` serves both the read and the write of `a[i] += 1`, and of a `&mut a[i]` argument copied in and out of a call (§6). The key is computed once in both cases, as DOCS §7.3 requires.

### 4.1 Aliasing

Optimizations such as load/store elimination (OPTIMIZE.md §4.1) need to know when two accesses can touch the same element. The IR guarantees:

- **Distinct array objects never share storage.** A store to array `a` can't change any element of array `b`. That holds through calls too, because no references survive lowering (§6) and Mist has no other way to name an array twice.
- **Within one array, two elements alias exactly when their indices are equal.** `elem a, 1` and `elem a, 2` are disjoint. `elem a, i` and `elem a, j` may alias unless range or value analysis shows `i ≠ j`. Two element references made from the same `elem` instruction always alias, because they are the same SSA value.
- **An element reference stays valid** for the whole function. It names a position in the array, not a copy of the value. A `load` after a `store` through any reference to the same element sees the stored value.
- **Arrays of structs split by field (above) never alias across fields.** `a[i].x` and `a[i].y` are in different arrays.
- Storage selection must keep these guarantees. If two arrays share a `lookup` category (DOCS §5.5 "Sharing a category between arrays"), each takes a part of it of its own, so their content indices stay disjoint.

### 4.2 Bounds

`elem a, i` is defined only for an index in range. Its precise meaning:

- The index is a `number`. It is **truncated toward zero** to an integer before use, which is what MLOG's `read` and `write` do with a fractional memory address. Every storage strategy must give the same answer, so a strategy that selects among variables, or derives a key with `lookup`, applies the same truncation.
- After truncation, each index must be in `0 ≤ i < N` for its dimension.
- **Constant indices are checked by the checker** (SEMANTICS §3.7). An out-of-range constant index never reaches the IR.
- **Other indices get a run-time check** where needed. If range analysis (§7) can't prove the index is in range, lowering to MLOG inserts a test before the access that executes `stop` when it fails. An `elem` that range analysis proves in range is marked **unchecked** (printed `elem a[i] unchecked`) and gets no test. This matches the stack-overflow rule in DOCS §7.3: the failure is visible instead of reading or writing some other variable or memory slot. The check is attached to `elem`, so it runs once even when the element is both read and written.
- **An `elem` from an `unsafe` block**, or any `elem` under `--unsafe` (SEMANTICS.md S20), is unchecked from the start and printed `elem a[i] unsafe`: nothing was proven about its index, so no pass may conclude anything from it, and it never replaces a checked `elem` of the same element. Range analysis turns it into an ordinary unchecked one where it proves the index. A `copy_array` carries the same mark for its leading indices.
- `for x in arr` and other compiler-generated indices carry a range that proves them in bounds, so they never need the check.

### 4.3 Whole-array operations

- `copy_array dst[i…], src[j…]` copies every element of a whole array, or of the sub-array selected by leading indices. The leading indices are truncated and checked like an `elem`'s (§4.2): an index out of range stops the program. Lowering emits it for an array assignment or move. The optimizer can remove it by making `dst` and `src` the same object when `src` is dead afterwards, as it is after a move.
- An array used by value is passed on as the object of the variable it was moved from, without a copy, except where code that runs before the use could change it. Then lowering copies it first: when a later argument, field, element or index assigns that variable, as in `f(v, { v = [7, 8]; 0 })`; when the same call also borrows it `&mut`, as in `f(&mut v, v)`; and when a block gives an array to index or walk, as in `for x in { v } do`.
- A constant with parts (SEMANTICS.md S21) has its scalars used directly. Its arrays are filled at the start of the entry point, if anything names the constant, and passed to the functions that use it, or that call one which does, as what a closure uses is (S32). An element at a known index is its value.
- An array literal `[a, b, c]` becomes one `elem` and `store` per element, with constant indices. `[v; N]` does the same with the same value.

---

## 5. Instructions and terminators

**Decision I5: the instruction set.**

| Instruction                  | Meaning                                                                      |
|------------------------------|------------------------------------------------------------------------------|
| `v = copy x`                 | A copy. Lowering avoids most of them; out-of-SSA adds more.                  |
| `v = op x, y`                | A pure operation. The operators are MLOG's `op` set (`add`, `idiv`, `equal`, `land`, `shl`, …), so code generation maps each to one `op` instruction. |
| `e = elem a, i`              | Select an array element (§4).                                                |
| `v = load e` / `store e, v`  | Read or write a selected element.                                            |
| `copy_array dst[i…], src[j…]`| Copy a whole array or a sub-array.                                           |
| `v = text_read [c…], i`      | Code `trunc(i)` of a constant list, `null` past its ends (STORAGE.md M8, OPTIMIZE.md O15). Pure; made only by storage selection and after. |
| `v1, … = call f(x1, …)`      | Call a function (§6).                                                        |
| `v1, … = mindustry …`        | A Mindustry operation (§6).                                                  |

Terminators:

| Terminator                                 | Meaning                                                                 |
|--------------------------------------------|-------------------------------------------------------------------------|
| `jump b(args)`                             | Go to block `b`, passing its parameters.                                |
| `branch cmp x, y ? b1(args) : b2(args)`    | Compare and go to `b1` or `b2`. `cmp` is a `jump` condition (`equal`, `lessThan`, …), so a comparison that is only branched on needs no `op`. |
| `return x1, …`                             | Return from a function.                                                 |
| `end`                                      | Finish the entry point. MLOG then starts the program again from line 0. |
| `unreachable`                              | Control can't get here, e.g. after a `match` that covers every case, or after `stop`.    |

---

## 6. Calls and Mindustry operations

**Decision I6: calls are abstract, and references are gone.**

- `call f(args)` names the callee and passes scalars and array objects. Call lowering (DOCS §7.3) later turns it into an inlined body, a call by address or a stack call.
- **A closure is a function** (SEMANTICS.md S32). The variables around it that it uses are extra arguments, after its own, passed like a `&` or `&mut` to them. Each function on the way to its call takes them too, so nothing in the IR knows about closures. A function that gives a closure (SEMANTICS.md S48) returns the values of its variables that this uses, and its caller holds them in variables of its own.
- **References don't exist in the IR.** A struct argument is passed field by field. A `&mut` argument is passed in, and its final value comes back as an extra result that the caller writes back to the same place. So `f(&mut a[i])` lowers to:

  ```text
  e  = elem a, i
  x  = load e
  x2 = call f(x)          ; f returns the final value of its &mut parameter
  store e, x2             ; written back through the same element: one key
  ```

  This is DOCS §7.3's copy-in/copy-out, made explicit. A `&` argument is passed in and nothing comes back; a borrowed temporary value is lowered like an argument passed by value. Inside the callee, a reference parameter is an ordinary value: `*p = v` just defines a new SSA value for `p`.
- An array result is copied into the caller's array object. An `elem` of that array from before the call names the same element after it, with its new value, so it may move out of a loop around the call.
- An array passed by reference is passed as the array object itself. Whether its elements are copied into the callee's frame, or the callee works on the caller's storage, is left to call lowering and storage selection, because it depends on where the array lives.

**Exclusivity.** Copy-in/copy-out is only correct because nothing else can observe a borrowed place during the call. The IR relies on these guarantees, which the checker enforces (SEMANTICS S11 and §7.2):

1. **A `&mut` place is exclusive for the call.** No other argument of the same call borrows an overlapping place, either `&` or `&mut`. So the write-backs after a call never overlap each other, and their order doesn't matter.
2. **Values passed by value are read before the call.** In `f(&mut x, x)`, the second argument is `x`'s value before the call. Lowering evaluates every argument, including the loads for copy-in, before the `call`.
3. **The callee can't reach the caller's variables** except through its parameters: functions can't see top-level bindings (S2), and references can't be stored or returned (S11). So a `call` reads and writes nothing of the caller's except its arguments and the places its results are written back to.
4. **Shared `&` arguments are not written back.** A `&` parameter can't be assigned, so its value at return is its value at entry.

From these, an optimization may treat a `call` as:

- reading exactly its argument values, and the arrays passed to it;
- writing exactly the places that receive its write-backs, and the arrays passed `&mut`;
- not touching any other array, element or value of the caller.

A Mindustry operation with effect `reads` or `writes` (below) has world effects as well, so calls must also stay in order with those. Whether a function body has world effects is recorded on the IR function, so a call to a function with none can be moved or removed like a pure operation.

**Decision I7: Mindustry operations are one instruction kind with an effect class.** `mindustry` names an MLOG operation and its operands. Each operation has an **effect**:

| Effect   | Meaning                                         | Example        |
|----------|-------------------------------------------------|----------------|
| `pure`   | Depends only on its operands                    | `lookup`       |
| `reads`  | Reads world state; can't be moved past a write  | `sensor`       |
| `writes` | Changes world state or a buffer                 | `print`        |

Dead-code elimination may remove `pure` and `reads` operations whose results are unused. Common subexpression elimination may merge `pure` ones. `idiv` is an ordinary `op`. The operations of the game's API are listed in MINDUSTRY.md §2; two others are:

- `print(x)`, effect `writes` (S13).
- `v = builtin(@x)`, effect `reads`: reads a built-in variable that can change while the program runs, such as `@unit` (changed by `ubind`), `@time` or `@tick`. A source expression `@unit` lowers to one such read, so `let u = @unit;` keeps the unit it read even after a later `ubind`. Only the built-ins listed as constants in §3 are used directly as operands.

---

## 7. Metadata

**Decision I8: numeric ranges as optional annotations.** Any `number` SSA value may carry a range: lower and upper bounds, and whether it is always an integer. Because values are SSA, one range per value holds everywhere the value is used.

- Ranges are for `number` values. `bool` and enum values don't need them, because their type already says what they can be (I2).
- Lowering seeds the ranges it knows for free: the counter of `for i in a..b`, when `a` is an integer constant and `b` a constant. The range is on the loop header's counter, which also takes the value that ends the loop, so it is `[a, a + ⌈b − a⌉]`: `0..4` gives `[0, 4]` and `0..2.5` gives `[0, 3]`. The tighter range inside the body, `[0, 3]` for `0..4`, comes from the branch condition, through the range query of OPTIMIZE.md O10. The hidden counter of `for x in arr` gets `[0, N]` the same way.
- Range analysis (OPTIMIZE.md §7) fills in the rest. Storage selection and the bounds checks of §4.2 read them.

---

## 8. Lowering

This section plans how each AST construct is lowered. It follows the checker's `Analysis` tables (types, resolved names and bindings, all by node identity) and never resolves a name again.

**Program.** Each function becomes an IR function. The top-level statements become the **entry function**, which ends in `end` (GRAMMAR D6, SEMANTICS S2).

**Expressions** are lowered to an operand. Block-like expressions used as values pass their result as a block argument to the block where the branches join.

| Construct             | Lowering                                                                     |
|-----------------------|------------------------------------------------------------------------------|
| `a and b`, `a or b`   | Branches: `b` runs only when needed. The join block takes the result.       |
| `if` / `match` value  | Each branch jumps to the join block with its value.                          |
| Comparison as a value | `op equal …`. As a condition, it becomes the `branch` itself.                |
| `match`               | A chain of `branch equal` tests, one per pattern, or two tests for a range with two ends, then the arm's condition. A jump table through `@counter` is an optimization for later. The last test is dropped when the match is exhaustive. A pattern with parts tests the variant first and then each part, in order. |
| `E::V(x)`             | The leaves of the enum's struct (SEMANTICS.md S33): the variant's number, `x`, and `undef` for the values of other variants. |
| `while c do b`        | Header block tests `c`; body jumps back to the header.                       |
| `repeat b until c`    | Body, then a condition block, which `continue` targets; it branches back to the body while `c` is false. |
| `for i in a..b`       | `a` and `b` are evaluated **once**, before the loop. A latch block increments the counter and is the `continue` target. |
| `for x in arr`        | A hidden counter selects `elem arr, k` and loads it.                          |
| `break` / `continue`  | A jump to the loop's exit or continue block, passing the current values of the variables it carries. |
| `return`              | `return`, with struct values as their fields and `&mut` parameters' final values appended (§6). |
| Never-typed code      | After `return`, `break`, `continue` or `stop()`, lowering stops emitting into the current block. Code the checker already reported as unreachable is not lowered. |

**Decision I9: `for` bounds are evaluated once.** In `for i in a..b`, a change to a variable used in `b` while the loop runs doesn't change the number of iterations, as in Rust.

**Tooling.** Two helpers come with the IR:

- A **printer** to a stable text format, used by golden tests, as the AST has `sexpr`.
- A **verifier**, run in tests after lowering and later after every pass. It checks that every block ends in one terminator, every jump passes the right number and types of arguments, every value is defined before its uses (by dominance), and no `elem` survives storage selection.
- A **reference interpreter** with MLOG's numeric semantics (OPTIMIZE.md §2). It runs the entry function once and records what it prints. Tests run every program before and after optimization and require the same output, so a pass that changes behaviour is caught even when it leaves the IR structurally valid. It also fails, as a compiler bug, when a value leaves its range (I8) or an unchecked `elem` gets an index out of range, so a wrong range is caught too.

---

## 9. Summary of decisions

| #  | Topic               | Decision                                                                  |
|----|---------------------|---------------------------------------------------------------------------|
| I1 | Shape               | CFG of basic blocks; SSA with block parameters, built during lowering    |
| I2 | Scalar types        | Values keep their Mist types (`bool`, enums, content, …); numeric encoding at code generation; `()` erased |
| I3 | Structs             | Split into one value per field during lowering                           |
| I4 | Arrays              | Abstract array objects; `elem` selects an element once, `load`/`store` use it; storage selection rewrites `elem`. Distinct arrays never alias; elements alias iff indices are equal. Index truncated, must be in `0 ≤ i < N`; unproven indices checked with `stop` |
| I5 | Instructions        | `copy`, `op`, `elem`, `load`, `store`, `copy_array`, `call`, `mindustry`; terminators `jump`, `branch`, `return`, `end`, `unreachable` |
| I6 | Calls               | Abstract `call`; no references: `&mut` becomes an argument plus an extra result. Exclusivity (from S11) lets a call read only its arguments and write only its write-backs |
| I7 | Mindustry operations | One instruction kind with an effect class: `pure`, `reads` or `writes` |
| I8 | Ranges              | Optional per-value range and integer flag, seeded by lowering              |
| I9 | `for` bounds        | Evaluated once, before the loop                                           |
