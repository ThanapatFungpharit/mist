# Mist — Optimization

This document specifies the IR-to-IR optimizations of TODO §6 (DOCS.md §8). They run between lowering (IR.md) and the later stages: storage selection (TODO §7), call lowering (DOCS §7.3) and code generation.

DOCS.md stays the source of truth for intent. Where it leaves something open, this document proposes a default marked **Decision O*n***. All decisions are listed in §8 for review. They are proposals until the passes are built on them.

---

## 1. Ground rules

**Decision O1: passes never grow the program.** DOCS §8.1 puts the 1,000-instruction limit first. Every pass in this document must leave the IR with no more instructions than it found, counting each IR instruction as at least one MLOG instruction. A pass may *move* an instruction (loop-invariant code motion, §5) but never duplicate it. Transformations that trade size for speed, such as inlining and loop unrolling, belong to call lowering and later stages, where the instruction budget is known.

**Decision O2: the cost model is MLOG's, not a CPU's.** Every `op` is one MLOG instruction, whatever the operator. `mul` costs the same as `add`, and `pow` the same as `mul`. So a rewrite only pays if it removes instructions, either from the program or from a loop body. Classic strength reduction, such as `x * 2` to `x + x`, gains nothing and is not done (§5).

**Decision O3: passes run to a fixed point.** The optimizer is a list of passes, each a function from an IR function to "changed or not". The list runs repeatedly until nothing changes, with a cap on the number of rounds as a safeguard. In tests, the verifier (IR.md §8) runs after every pass, so a broken pass is caught where it breaks the IR.

Passes work on one function at a time. The only cross-function information is a per-function **summary** (§4.2), computed before the passes run.

---

## 2. What may be folded

Folding a constant expression means computing at compile time what MLOG would compute at run time. The result must be the one the game produces, including its corner cases. These behaviors were **confirmed in game** with one test program (one `op` per variable, results read from the variables view):

| Instruction                         | Result                  | What it shows                                              |
|-------------------------------------|-------------------------|------------------------------------------------------------|
| `op div r 1 0`, `0 0`, `-1 0`       | `null`                  | No infinity: a non-finite result becomes `null`             |
| `op mul r 1e308 10`                 | `null`                  | Overflow also becomes `null`                                |
| `op sqrt r -1`, `op log r -1`       | `null`                  | No NaN either                                               |
| `op pow r -8 0.3333333333`          | `null`                  | `pow` of a negative base to a fraction is NaN, so `null`    |
| `op pow r 0 0`                      | `1`                     |                                                             |
| `op idiv r -7 2`, `7 -2`            | `-4`, `-4`              | `idiv` is the floor of the quotient                         |
| `op idiv r 7 0`, `op mod r 7 0`     | `null`                  | Division by zero                                            |
| `op mod r -7 3`, `7 -3`, `7.5 2`    | `-1`, `1`, `1.5`        | `mod` is the float remainder with the sign of the dividend  |
| `op add r null 1`                   | `1`                     | `null` counts as `0` in arithmetic …                       |
| `op equal r null 0`                 | `1`                     | … and in `equal`                                            |
| `op sub r x x`, `x` null            | `0`                     | An arithmetic result is a number even from `null` operands  |
| `op equal r 0.1 0.1000001`          | `1`                     | `equal` allows a tolerance (about `1e-6`)                   |
| `op equal r 0.1 0.11`               | `0`                     |                                                             |
| `op strictEqual r 0.1 0.1000001`    | `0`                     | `strictEqual` has no tolerance                              |
| `op lessThan r 1 1.0000001`         | `1`                     | Ordering comparisons are exact                              |
| `jump` `equal`, `lessThan`, `strictEqual` | as `op`           | A `jump` compares exactly as the matching `op` does          |
| `op shl r 1.5 1`                    | `2`                     | Bitwise operands are truncated toward zero to 64-bit integers |
| `op shl r 1 64`                     | `1`                     | The shift count is taken modulo 64                          |
| `op shr r -5 1`                     | `-3`                    | `shr` is an arithmetic shift                                |
| `op not r 6 0`, `3.4 0`, `-4 0`     | `-7`, `-4`, `3`         | `not` is the bitwise complement of the truncated operand (the second operand is unused) |
| `op and r 5.7 3`, `-5.7 3`          | `1`, `3`                | `-5.7` truncates to `-5`, in two's complement               |
| `op xor r 1e16 1`                   | `1e16`                  | The integer result is converted back to a float, rounding   |
| `op add r 0.1 0.2`                  | `0.30000000000000004`   | Ordinary 64-bit float arithmetic                            |
| `op add r 9007199254740992 1`       | `9007199254740992`      | Above 2⁵³, integers round                                   |

A second program checked 41 further cases with `strictEqual` and printed the failures to a message block. 40 passed:

- `pow 0 -1` and `pow -8 0.5` are `null`, and so is `idiv 1e308 1e-308` (but see the caveat below); `pow -8 3` is `-512`; `pow 2 0.5` is `1.4142135623730951`.
- `idiv` is the floor also for fractions (`7.5 idiv 2 = 3`, `-7.5 idiv 2 = -4`); `mod` keeps the dividend's sign for fractions (`-0.5 mod 1 = -0.5`, `7.5 mod -2 = 1.5`).
- `equal` and `notEqual` treat `1` and `1.000000001` as equal, and `1` and `1.001` as different. `lessThanEq`, `greaterThan` and `greaterThanEq` are exact.
- `shl 1 65` is `2`. Values beyond the 64-bit range clamp: `shr 1e19 62` is `1`, and `and -1e19 1` is `0` (see the caveat below).
- `null` reads as `0` in `lessThan`; `1e308 * 0` and `null * 0` are `0`.
- Literals such as `0.30000000000000004`, `0.3333333333333333` and `0.1` read back exactly as the results of `0.1 + 0.2`, `1 / 3` and `1 / 10`.
- **Caveat.** Since an unparsable literal becomes a `null` variable, three results are only *consistent with* the rule, not proof of it: `1e-300 * 1e-300` is `0`, `idiv 1e308 1e-308` is `null`, and `and -1e19 1` is `0`. Each would come out the same if its exponent literal (`1e-300`, `1e-308`, `-1e19`) had become `null` instead. `1e308` and `1e19` did parse, since `1e308 * 10` gave `null` and `shr 1e19 62` gave `1`, but negative exponents and a minus sign with an exponent are unconfirmed.
- **The one failure:** `shl 1 -1` was not `strictEqual` to the literal `-9223372036854775808`. A follow-up showed why: MLOG can't parse that literal, so it became the name of a variable holding `null` (DOCS §5.5, "Keys are names, not positions"). The behavior of a negative shift count is still unknown. The rules below avoid both.

So the model is: numbers are 64-bit floats; any result that would be infinite or NaN is stored as `null`; `null` reads as `0` in arithmetic and comparisons, and arithmetic always produces a number or `null`, never anything else.

**Decision O4: fold exactly as MLOG computes.**

- The folder evaluates each operator with the rules of the table: float arithmetic, `floor` for `idiv`, the float remainder for `mod`, truncation to 64-bit integers for bitwise operators (including `not`, the complement) with the shift count modulo 64, the `equal` tolerance, and exact ordering comparisons.
- **A result that would be `null` is not folded.** The IR has no `null` constant (I2), and a `null` printed as `null` differs from any number. So `1 / 0` stays as it is, and so does any operation whose folded result is not finite.
- `equal` and `notEqual` on numbers are folded only when the operands differ by less than `1e-9` or by more than `1e-3`, so the exact tolerance can't matter. Ordering comparisons fold exactly.
- Shifts fold only for a shift count from 0 to 63. More generally, the folder **never produces a constant larger than 2⁵³ in magnitude**: a folded constant ends up as an MLOG literal, and it is not confirmed that literals that large read back exactly. Plain decimals up to that size read back exactly (`0.30000000000000004`, `0.3333333333333333`, `0.1`). **Code generation must write number literals in plain decimal form**: exponent forms such as `1e-07`, which Python's `repr` produces for `1/10000000`, aren't confirmed to parse.
- Operations on `bool`, enum, string and content constants always fold: `not true`, `E::A == E::B`, `@copper == @lead`.
- **Algebraic identities follow the `null` rule.** A `number` value may be `null` at run time, for example the result of a division by zero, and `null` reads as `0` but prints as `null`:
  - `x - x` and `x * 0` become `0` for any `x`. `null - null` is `0`, and there is no infinity or NaN that could make them differ.
  - `x + 0` and `x * 1` become `x` only when `x` can't be `null`: when range analysis (§7) gives `x` a finite range. Otherwise `null + 0` would print `0` before the rewrite and `null` after it.

The table lives in the code next to the folder, with a test per row.

---

## 3. Scalar optimizations

These work on SSA values and are standard. The IR's SSA form (I1) makes each one a single walk.

- **Sparse conditional constant propagation** (Wegman and Zadeck) combines constant propagation and folding with branch folding. A branch whose condition becomes constant loses its dead edge, and code reachable only through dead edges is never considered, so a constant computed on one side of an `if` doesn't block folding on the other.
- **Copy propagation** replaces each `v = copy x` by `x` and removes trivial block parameters, the same cleanup lowering does once (IR.md §8).
- **Global value numbering** finds pure operations computed twice, where the first dominates the second, and reuses the first result. It covers `op` (with the operands of commutative operators in a fixed order), `pure` Mindustry operations, and `elem` (§4.3). It never merges a `load`, a `reads` operation such as `builtin(@unit)`, or a call. The merged value keeps the range of the first definition: the second one's range may rest on branch conditions that only hold where it was computed (§7).
- **Dead-code elimination** removes instructions whose results are unused and that have no other effect: `copy`, `op`, `elem` proven in range, `load`, `pure` and `reads` Mindustry operations, and calls whose summary (§4.2) says the callee has no world effects, changes no array and always comes back. Unused block parameters are removed with their jump arguments.

---

## 4. Arrays

### 4.1 Load and store elimination

The aliasing rules of IR.md §4.1 decide when two accesses touch the same element: never for different arrays, always for the same `elem` value, and for two `elem`s of one array exactly when all their indices are equal. When equality can't be decided, the accesses are assumed to alias.

**Decision O5: load and store elimination works within a function, on the aliasing rules.**

- **Store-to-load forwarding.** A `load` that must read what a dominating `store` wrote, with no possibly aliasing store or call in between, is replaced by the stored value.
- **Redundant loads.** A second `load` of an element that must hold the same value as at a dominating `load` reuses that load's result.
- **Dead stores.** A `store` that is overwritten before anything could read it is removed.
- **Dead arrays.** An array that is never read, returned, copied from or passed to a call, and isn't a parameter, has all its stores removed.

Forwarding and redundant loads use a forward data-flow analysis of "available element values", killed by stores that may alias, by a `copy_array` into the array, and by calls that may write the array (§4.2). An element is named by its array and its indices, constants truncated, so two `elem`s that select the same element agree even when neither dominates the other. Two indices are known to differ when they are different constants or their ranges (§7) don't overlap once truncated. Where control flow joins, an element stays available only with the same value on every incoming path; no block parameter is added to merge different values, since that would add a `set` per edge.

As built, **dead stores are found within a block**: a store followed in its block by a store to the same element, with no load that may alias, no `copy_array` from the array and no call given the array in between. Block merging (§6) makes blocks long, so this covers straight-line code. A store whose only overwrite is in another block is kept.

A removed `store` leaves its `elem` behind, so its bounds check still runs; dead-code elimination removes the `elem` only if it is proven in range.

**For storage selection (TODO §7).** Forwarding relies on IR.md §4.1: a `load` sees exactly the value stored. A `number` element may hold `null`, for example after `a[0] = 1 / 0`, and the forwarded value prints `null`. If a Memory Cell reads a stored `null` back as `0` (not confirmed in game), an array that may hold `null` must not be put in a memory block, or every load would have to come from storage.

### 4.2 Calls

A call reads and writes only what its arguments give it (IR.md §6, exclusivity). For arrays, the IR passes the array object and doesn't say whether the callee writes it.

**Decision O6: per-function summaries, computed from the bodies.** Before optimizing, each function gets a summary:

- which of its array parameters it may write: by a `store`, a `copy_array` into it, or by passing it to a call that may write it;
- whether it has world effects (already recorded, IR.md I6); and
- **whether a call to it might not come back normally**: it contains an `elem` not proven in range, which may `stop` the program (IR.md §4.2), or a loop, which may run forever, or it calls a function that might not come back, itself included.

Summaries are computed over the call graph to a fixed point. The written parameters start empty and grow; "might not come back" starts true and shrinks, so a function on a cycle of the call graph keeps it, since recursion might never end. A call kills available values only for the arrays its callee may write. This is more precise than the declared `&` or `&mut`: a function that takes `&mut a` but only reads it doesn't kill anything.

**Decision O11: a call is removed only if it surely comes back.** A call whose results are unused, to a function with no world effects that writes no array, may still `stop` the program or never return. Removing it would let the code after it run, such as a `print`. So dead-code elimination removes a call only when its summary also says it comes back.

Each function is optimized with the summaries of the others as they are at that point. A summary from unoptimized code is still sound, only less precise: optimization removes stores and proves indices in range, it never adds them.

### 4.3 Dynamic-key reuse

`elem` is a pure selection (IR.md I4): two `elem a, i` with the same array and the same index values name the same element. Global value numbering (§3) merges them, so an element selected twice is selected once. Storage selection then computes one key (or one address) for it, which is what DOCS §8.2 asks for in "dynamic-key reuse".

Two points keep this sound:

- An `elem` carries the bounds check of IR.md §4.2. Merging two of them keeps the first, which dominates the second, so the check still runs before either access.
- Reusing a key between *different* arrays that share an index, or between iterations, depends on where the arrays live, so it is part of storage selection (TODO §7), not this section.

---

## 5. Loops

Loops are found from the dominator tree: a back edge is a jump to a block that dominates its source. A loop's **preheader** is the loop header's only predecessor from outside the loop, ending in a `jump` to the header.

As built, **a preheader is never created**: a loop without one is left alone. `while` and `for` lowering always produce one. A preheader created with nothing to move into it would be an empty block that only jumps on, which control-flow simplification (§6) removes, and the next round would create it again: the passes would never reach a fixed point (O3).

**Decision O7: loop-invariant code motion with care for traps.** An instruction whose operands are all defined outside the loop is moved to the preheader when:

- it is pure (`op`, `copy`, `pure` Mindustry operation); or
- it is an `elem` whose indices range analysis proves in bounds **at the preheader**; or
- it is a `load` of an `elem` defined outside the loop or moved out of it, and no `store`, `copy_array` or call in the loop may write the array.

An `elem` may `stop` the program when its index is out of range (IR.md §4.2), so it can't be moved to a place where it runs although the loop body wouldn't have run it. As built, this is narrower than "it dominates the loop's exits": an `elem` that dominates the exits could still stop the program *after* a `print` earlier in the same iteration, and moving it would stop the program before the `print`. A moved `elem` is marked unchecked.

A moved value loses its range. Its range may rest on branch conditions that held where it was (§7), such as the loop test, and not in the preheader. Range analysis computes a new one in the next round.

A `while` or `for` body may run zero times. A hoisted instruction then runs once although it wasn't needed. That costs one executed instruction once, against saving one per iteration, which is accepted.

**Decision O8: strength reduction only where it removes instructions.** Because every `op` costs one instruction (O2), the useful case is an **induction variable** whose multiply can be replaced by an add that is already there or that replaces several instructions. For example, `j = i * 3` in a loop over `i` becomes its own variable stepped by `+ 3`, which only pays if the multiply disappears and no new instruction is added per iteration, such as when `i` itself is then dead. Each candidate is checked against the instruction count before and after.

As built, one case is handled, where the count always drops by one: a loop counter `i` that starts at an integer constant and steps by an integer constant, used only by its own step, by one `mul i, c` with an integer constant `c`, and by branches comparing it with integer constants. `i` is replaced by `j = i · c`: it starts at `start · c`, steps by `step · c`, and each test `i < n` becomes `j < n · c`, the comparison flipped when `c` is negative. Every number involved must be an integer of at most 2⁵³, using the range of `i`, so the products are exact and each test keeps its outcome. So `for i in 0..10 do { print(i * 3); }` loses its multiply. A counter also used elsewhere, such as an array index, is left alone.

---

## 6. Control flow

**Decision O9: control-flow simplification on the IR.** These run after every other pass:

- Fold a `branch` whose condition is constant into a `jump`. A `branch` with both edges to the same block and the same arguments becomes a `jump`.
- **Jump threading.** A block with no instructions and no parameters that only jumps to another block is removed, and the jumps to it go straight to its target.
- Merge a block into its predecessor when the predecessor jumps only to it and it has no other predecessor.
- Remove unreachable blocks.

These remove the jump-only blocks lowering leaves (IR.md §8). The final instruction layout, such as which block falls through to which, is chosen by code generation, because the cost of a jump depends on the order of blocks in MLOG.

---

## 7. Numeric range analysis

**Decision O10: interval analysis on SSA values, with branch refinement.**

- Each `number` value gets an interval `[lo, hi]` and an integer flag, as in IR.md I8. Constants, seeded ranges and the operators give intervals; block parameters join the intervals of their incoming arguments. At loop headers, an interval that keeps growing is **widened**, so the analysis always ends.
- Because SSA values have one range everywhere (I8), facts learned from a branch, such as `i < n` in a loop body, aren't stored on the value. Instead, a query asks for **the range of a value in a block**, and intersects the stored range with the conditions of the branches that dominate the block. `for i in 0..N` then gives `i` the range `[0, N − 1]` in the body.
- Ranges are used to remove bounds checks (IR.md §4.2), to allow loop-invariant motion of `elem` (O7), and by storage selection (TODO §7).
- Every arithmetic rule respects §2: a result that might be `null` (a division by a range containing 0, an overflow, `pow` of a negative base) has no range. A value with a range is therefore known not to be `null`.

As built:

- **A range is never infinite.** An operation whose bound would be infinite gets no range, since MLOG would hold `null`. So `x = x * 2` in a loop has no range, and `x + 0` stays (O4).
- **Operations see the ranges of their operands in their own block.** `i + 1` in the body of `while i < 10` gets `[1, 10]`, so the counter's range at the header converges to `[0, 10]` with no widening. A stored range is therefore true where the value is defined; a pass that moves an instruction to another block clears its range (O7).
- **Only a value that can't be `null` is narrowed by a branch.** `null < 10` holds, since `null` reads as `0`, so a test proves nothing about a value without a range, such as a parameter. `equal` and `notEqual` don't narrow, because of their tolerance.
- **Widening uses thresholds.** After a parameter's range has grown twice, a growing bound jumps to the next constant the function compares or computes with (each constant `c` gives `c`, `c ± 1`, `⌊c⌋` and `⌈c⌉`), and past the last one the value gets no range.
- **Ranges already on values stay true**, such as those lowering seeds on `for` counters (I8). Each result is intersected with them, so a pass only ever narrows a range, and reports a change only when it does.
- Bitwise results are always finite integers, `null` reading as `0`, so they always have a range: `[−2⁶³, 2⁶³]`, or `[0, c]` for `and` with an operand in `[0, c]`.
- An `elem` whose indices are proven in range in its block is marked **unchecked** (IR.md §4.2): code generation emits no bounds test for it, and dead-code elimination may remove it.

---

## 8. Decisions to review

| #   | Topic                    | Proposal                                                                         |
|-----|--------------------------|----------------------------------------------------------------------------------|
| O1  | Program size             | No pass adds instructions; size-for-speed trades belong to later stages          |
| O2  | Cost model               | Every `op` is one MLOG instruction; rewrites pay only by removing instructions    |
| O3  | Pass structure           | Passes run to a fixed point; the verifier runs after each pass in tests          |
| O4  | Constant folding         | Fold with MLOG's confirmed semantics (§2); never fold a result that would be `null`; `x + 0` and `x * 1` only for values proven non-`null` |
| O5  | Load/store elimination   | Forwarding, redundant loads, dead stores (within a block) and dead arrays, on the IR aliasing rules |
| O6  | Calls                    | Per-function summaries of which array parameters a function writes and whether a call to it might not come back, from its body |
| O7  | Loop-invariant motion    | Only with an existing preheader; hoist pure code; hoist `elem` only when its indices are proven in range at the preheader, `load` when the loop writes nothing to its array |
| O8  | Strength reduction       | Only for induction variables, and only when the instruction count drops; built for a counter used by one multiply and constant tests |
| O9  | Control flow             | Branch folding, jump threading, block merging, unreachable-block removal          |
| O10 | Range analysis           | Finite intervals on SSA values, widening with thresholds, branch refinement by query; proven `elem`s marked unchecked |
| O11 | Removing calls           | Only when the summary says the call has no effect and surely comes back          |
