# Mist — Optimization

This document specifies the optimizations of the IR (DOCS.md §8). They run between lowering (IR.md) and the later stages: storage selection (STORAGE.md), call lowering (CALLS.md) and code generation (CODEGEN.md).

Each design choice is a numbered **Decision O*n***, which the code cites. §9 lists them.

---

## 1. Ground rules

**Decision O1: the objective is the dynamic instruction count; size is only a budget.** DOCS §8.1 makes the number of instructions executed the one objective. The passes in this document are *cleanup* passes: each leaves the IR with no more instructions than it found (counting each IR instruction as at least one MLOG instruction), so they can run to a fixed point anywhere. A pass may *move* an instruction (loop-invariant code motion, §5) without duplicating it. Transformations that grow the program to run faster, such as inlining, loop unrolling and code duplication, are *trades*: each is taken when it lowers the dynamic count and the program still fits in 1,000 instructions, and the cleanup passes run again after it. A trade is never rejected only because it makes the program larger. As built, the trades are inlining every non-recursive function (CALLS.md C2), full unrolling (O12), duplicating joins that receive constants (O13), repeating the body of loops that shift their values (O19), an arm for each element of a small array (STORAGE.md M9), loop tests at the bottom and tail duplication in code generation (CODEGEN.md G4, G10). The compiler tries them at decreasing budgets and keeps the fastest program that fits (DECISIONS.md V8).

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
- Shifts fold only for a shift count from 0 to 63. More generally, the folder **never produces a constant larger than 2⁵³ in magnitude**: a folded constant ends up as an MLOG literal, and it is not confirmed that literals that large read back exactly. Plain decimals up to that size read back exactly (`0.30000000000000004`, `0.3333333333333333`, `0.1`). **Code generation must write number literals in plain decimal form**: exponent forms such as `1e-07` for `1/10000000` aren't confirmed to parse. Past 2⁶³, where digits can't be read, a literal has an exponent (CODEGEN.md §2.1), and only a negation is folded: it is exact. And a non-integer is folded only if some plain decimal reads back as exactly that number in the game (`numbers`, CODEGEN.md §2.1): the game's reader isn't correctly rounded, so otherwise the folded program would hold a different number than the unfolded one.
- Operations on `bool`, enum, string and content constants always fold: `not true`, `E::A == E::B`, `@copper == @lead`.
- **Algebraic identities follow the `null` rule.** A `number` value may be `null` at run time, for example the result of a division by zero, and `null` reads as `0` but prints as `null`:
  - `x - x` and `x * 0` become `0` for any `x`. `null - null` is `0`, and there is no infinity or NaN that could make them differ.
  - `x + 0` and `x * 1` become `x` only when `x` can't be `null`: when range analysis (§7) gives `x` a finite range. Otherwise `null + 0` would print `0` before the rewrite and `null` after it. Or when nothing could tell: every use of the result is an operand of arithmetic or of an ordered comparison, which read `null` as 0. A sum's first step, `0 + a * b`, mostly is one of these. So are the numbers given to `move`, `approach`, `pathfind`, `within`, `aim`, `mine` and `spawn_unit` (`Operation::reads_numbers`): the game reads them with `LVar.num`, where `null` is 0. An equality, a `print`, a store, a call, any other operation of the game or a block parameter may tell.

The table lives in the code next to the folder, with a test per row.

---

## 3. Scalar optimizations

These work on SSA values and are standard. The IR's SSA form (I1) makes each one a single walk.

- **Sparse conditional constant propagation** (Wegman and Zadeck) combines constant propagation and folding with branch folding. A branch whose condition becomes constant loses its dead edge, and code reachable only through dead edges is never considered, so a constant computed on one side of an `if` doesn't block folding on the other.
- **Copy propagation** replaces each `v = copy x` by `x` and removes trivial block parameters, the same cleanup lowering does once (IR.md §8).
- **Global value numbering** finds pure operations computed twice, where the first dominates the second, and reuses the first result. It covers `op` (with the operands of commutative operators in a fixed order), `pure` Mindustry operations, and `elem` (§4.3). It never merges a `load`, a `reads` operation such as `builtin(@unit)` or `rand`, or a call; the facts of a building have a pass of their own (O25). After storage selection it also drops a bounds `check` dominated by a check of the same index against the same or a smaller size: two arrays indexed by the same value need one check. The merged value keeps the range of the first definition: the second one's range may rest on branch conditions that only hold where it was computed (§7).
- **Constant chains** (O14, in `opt::peephole`): `(y + c1) + c2` becomes `y + (c1 + c2)`, a subtraction adding `-c`, and `(y * c1) * c2` becomes `y * (c1 * c2)`, when one rounding gives what two did. That holds for sums when `y` has an integer range and every sum stays within 2⁵³, and for products when every product is such an integer, or when the first step multiplies by `±2^k` (`k >= 0`), or the second does and `y` is an integer, without overflow: scaling by a power of two is exact. `(x + 0.1) + 0.2` is not merged: rounding twice can differ from rounding once. The first step stays if anything else uses it. A total of 0 leaves `y + 0`, which the identities make `y`, though `(y - 1) + 1` is `0` where `y` was `-0`: `-0` only carries its sign into later arithmetic, and prints, compares and divides (to `null`) as `0` does. Bitwise `(y | c1) | c2` becomes `y | (c1 | c2)`, and the same for `&` and `^`, when `y` has a range within `[-2⁵³, 2⁵³)` and both constants are integers there: the operators work on longs, and from operands in that 54-bit two's complement range they give a result in it, which converts back to a double exactly, so one step equals two, and the merged constant obeys the literal rule (O4). Past it, a step's result can round (`2⁵³ | 1` is `2⁵³` as a double). Packed `bool` arrays (STORAGE.md §5.5) chain only after storage selection, where each store reads and writes its word: the line optimizer merges those steps on the MLOG lines (CODEGEN.md G10).
- **Floor of a quotient** (O16, in `opt::peephole`): `floor(x / d)` becomes `idiv x d`, one instruction where there were two once nothing else uses the division. MLOG's `idiv` is `Math.floor(x / d)` over the same double quotient (§2), so the two differ only when that quotient isn't finite: `div` then stores `null`, whose `floor` is `0`, while `idiv` stays `null`. So the rewrite needs a quotient that is surely finite: a divisor that is a constant or a ranged value never `0`, and either at least `1` in magnitude, where a finite dividend (or a `null` one, read as `0`) can only shrink, or small enough that the dividend's range can't overflow. `floor(x / 0)` and `floor(x / d)` for an unranged `d` stay. Negative operands, non-integer divisors and `-0` need no condition: both sides round the one quotient down.
- **Dead-code elimination** removes instructions whose results are unused and that have no other effect: `copy`, `op`, `elem` proven in range, `load`, `pure` and `reads` Mindustry operations, and calls whose summary (§4.2) says the callee has no world effects, changes no array and always comes back. Unused block parameters are removed with their jump arguments. So is a branch that decides nothing (`analysis::deciding`): whichever way it goes, only such instructions run, no loop goes round and the function doesn't end before the ways meet again. The three are found together, as one mostly keeps another alive: a loop of 60 laps with an `if`, unrolled, whose result nothing uses is a chain of 60 branches, which would else go one at a time, over more rounds of the passes than O3 allows.
- **Sinking** (O23, in `opt::sink`): an operation whose result only some paths use is computed on those paths.

**Decision O23: a value is computed where it is used.** An `op`, a `text_read` or a `pure` operation moves down to the nearest block that dominates all its uses, where that block is estimated to run at least 1% less often (CODEGEN.md G11). It never moves into a loop it wasn't in, nor does a `reads` operation move at all: what it reads may change on the way. As one of the passes it never grows the IR. With what the speed level leaves of its budget (`sink_copies`, once loops are repeated), an operation may also be computed in up to 6 places, when no path meets two of them and together they run less often.

---

## 4. Arrays

### 4.1 Load and store elimination

The aliasing rules of IR.md §4.1 decide when two accesses touch the same element: never for different arrays, always for the same `elem` value, and for two `elem`s of one array exactly when all their indices are equal. When equality can't be decided, the accesses are assumed to alias.

**Decision O5: load and store elimination works within a function, on the aliasing rules.**

- **Store-to-load forwarding.** A `load` that must read what a dominating `store` wrote, with no possibly aliasing store or call in between, is replaced by the stored value.
- **Redundant loads.** A second `load` of an element that must hold the same value as at a dominating `load` reuses that load's result.
- **Dead stores.** A `store` that, on every path from it, is overwritten before anything could read it, or whose array of the function's own is gone first, is removed.
- **Dead arrays.** An array that is never read, returned, copied from or passed to a call, and isn't a parameter, has all its stores removed.
- **Unread elements.** An array of the function's own (as above, but loaded), whose every load has constant indices, loses its stores to the other constant indices. `let mut a = [0; 500]` with only `a[3]` read keeps one initial store, not 500.
- **Overwritten arrays.** For an array of the function's own, a backward data flow finds the stores after which, on every path, the whole array is written before any element is read; they are removed. What writes the whole array is a whole-array `copy_array` into it, or a *covering loop*:
  - its counter runs from 0 by 1 while `i < n` (or `i <= n - 1`), `n` being the array's one dimension;
  - it stores `a[i]` in a block that dominates its one latch;
  - its header is its only exit;
  - nothing in it reads the array.

  The end of the function counts as overwriting: the array is gone, and the next run of the program initializes it again. So `[0; N]` followed by `for i in 0..N { a[i] = f(i); }` loses its initialization.

Forwarding and redundant loads use a forward data-flow analysis of "available element values", killed by stores that may alias, by a `copy_array` into the array, and by calls that may write the array (§4.2). An element is named by its array and its indices, constants truncated, so two `elem`s that select the same element agree even when neither dominates the other. Two indices are known to differ when they are different constants or their ranges (§7) don't overlap once truncated. Where control flow joins, an element stays available only with the same value on every incoming path; no block parameter is added to merge different values, since that would add a `set` per edge.

**Dead stores are found across blocks**, by a backward data flow over the stored elements: the greatest fixed point of "on every path from here, this element is written again before anything could read it". A `store` to a known element establishes it. A `load` that may alias, an unknown `load` of the array, a `copy_array` from the array, a call given the array (as an argument or a result), and any other use of an element reference end it; a whole-array `copy_array` into the array establishes it for every element. Where control flow splits, an element must be overwritten on every successor. Where the function ends (`return`, `end`), every element of an array of its own (not a parameter, and not among the returned values there) counts as overwritten: the array is gone, and the next run of the program initializes it again. A parameter is copied out to the caller (DOCS §7.3), so a store to it is kept unless written again in the function. Element names hold SSA values, and a value defined in a loop holds another number on the next iteration, so the walk forgets an element when it passes the definition of one of its indices (an instruction, or a block parameter at the start of its block); a later store of `a[i]` on the next iteration is then another element. So `a[0] = 1; if c { a[0] = x; } else { a[0] = y; }` loses its first store, and a store followed on one path by a store to the same element and on the other by the end of the function goes too.

A removed `store` leaves its `elem` behind, so its bounds check still runs; dead-code elimination removes the `elem` only if it is proven in range.

**For storage selection (STORAGE.md).** Forwarding relies on IR.md §4.1: a `load` sees exactly the value stored. A `number` element may hold `null`, for example after `a[0] = 1 / 0`, and the forwarded value prints `null`. If a Memory Cell reads a stored `null` back as `0` (not confirmed in game), an array that may hold `null` must not be put in a memory block, or every load would have to come from storage.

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
- Reusing a key between *different* arrays that share an index, or between iterations, depends on where the arrays live, so it is part of storage selection (STORAGE.md), not this section.

---

## 5. Loops

Loops are found from the dominator tree: a back edge is a jump to a block that dominates its source. A loop's **preheader** is the loop header's only predecessor from outside the loop, ending in a `jump` to the header.

As built, **a preheader is never created**: a loop without one is left alone. `while` and `for` lowering always produce one. A preheader created with nothing to move into it would be an empty block that only jumps on, which control-flow simplification (§6) removes, and the next round would create it again: the passes would never reach a fixed point (O3).

**Decision O7: loop-invariant code motion with care for traps.** An instruction whose operands are all defined outside the loop is moved to the preheader when:

- it is pure (`op`, `copy`, `pure` Mindustry operation); or
- it is an `elem` whose indices range analysis proves in bounds **at the preheader**; or
- after storage selection, it is a `slot`, `address` or `key` (STORAGE.md M3): each only names where an element is and can't stop the program, since the `check` guarding its index is an instruction of its own, which stays where it is; or
- it is a `load` of an `elem`, `slot`, `address` or `key` defined outside the loop or moved out of it, and no `store`, `copy_array` or call in the loop may write the array. An `address` or `key` that doesn't record its array counts as reaching any array: a `load` through one isn't moved, and a `store` through one may write every array.

A `load` moved past the `check` of its index may run where the loop wouldn't have run it, or before the check stops the program: in MLOG a `read` past a block's end, or of a variable named by `null`, doesn't trap, and the value is never used. The reference interpreter reads such an element as `null`. This is what lets the word of a strip-mined packed loop (STORAGE.md §5.6) be read once per chunk rather than once per element.

A memory block could in principle be written by another processor. Like load and store elimination (O5), this pass takes an array's memory to be the program's own: a block that holds arrays can't also be linked (MINDUSTRY.md W1), so nothing else in the program writes it.

An `elem` may `stop` the program when its index is out of range (IR.md §4.2), so it can't be moved to a place where it runs although the loop body wouldn't have run it. As built, this is narrower than "it dominates the loop's exits": an `elem` that dominates the exits could still stop the program *after* a `print` earlier in the same iteration, and moving it would stop the program before the `print`. A moved `elem` is marked unchecked.

A moved value loses its range. Its range may rest on branch conditions that held where it was (§7), such as the loop test, and not in the preheader. Range analysis computes a new one in the next round.

A `while` or `for` body may run zero times. A hoisted instruction then runs once although it wasn't needed. That costs one executed instruction once, against saving one per iteration, which is accepted.

**Decision O8: strength reduction only where it removes instructions.** Because every `op` costs one instruction (O2), the useful case is an **induction variable** whose multiply can be replaced by an add that is already there or that replaces several instructions. For example, `j = i * 3` in a loop over `i` becomes its own variable stepped by `+ 3`, which only pays if the multiply disappears and no new instruction is added per iteration, such as when `i` itself is then dead. Each candidate is checked against the instruction count before and after.

As built, one case is handled, where the count always drops by one: a loop counter `i` that starts at an integer constant and steps by an integer constant, used only by its own step, by one `mul i, c` with an integer constant `c`, and by branches comparing it with integer constants. `i` is replaced by `j = i · c`: it starts at `start · c`, steps by `step · c`, and each test `i < n` becomes `j < n · c`, the comparison flipped when `c` is negative. Every number involved must be an integer of at most 2⁵³, using the range of `i`, so the products are exact and each test keeps its outcome. So `for i in 0..10 { print(i * 3); }` loses its multiply. A counter also used elsewhere, such as an array index, is left alone.

---

## 6. Control flow

**Decision O9: control-flow simplification on the IR.** These run after every other pass:

- Fold a `branch` whose condition is constant into a `jump`. A `branch` with both edges to the same block and the same arguments becomes a `jump`.
- **Jump threading.** A block with no instructions and no parameters that only jumps to another block is removed, and the jumps to it go straight to its target.
- **Branch threading.** An edge into a block with no instructions that only branches, on a condition already settled where the edge leaves, goes straight to the side that branch takes. The condition is settled when the edge is an arm of a branch on the same comparison (or its opposite, or its mirror `b > a` for `a < b`), or when it leaves a block that an arm of one dominates and that arm's block has no other predecessor. The comparison's operands are SSA values defined before that branch, so they still hold. MLOG comparisons never see NaN (an invalid number is `null`), so the negation of `<` is `>=`. The block is skipped only when its parameters are not used past it; otherwise code generation skips it (CODEGEN.md G4). Each edge is judged on the graph as the edges before it left it. Predecessors and the reachable blocks are kept current as edges move; the dominator tree is computed again only when an edge needs it, and the branches that may settle a condition are found by their operands rather than by a walk up the tree. A long `and` or `or` chain moves an edge per term, and most are settled by their own branch, so it is threaded in time about linear in its length.
- **Branches on stored comparisons.** A branch on `b == true`, where `b = x < y`, branches on `x < y` itself, through any number of `not`s. `op` and `jump` compare with the same functions in the game (`LogicOp` and `ConditionOp`, `null` included), and the `op` is removed once nothing else uses `b`.
- **Branches on one bit** (in `opt::peephole`). A branch on `b == true`, where `b = (w shr k) and 1` with a constant `k` from 1 to 52, as a packed `bool` is read (STORAGE.md §5.5), branches on `(w and 2^k) != 0` (and `b == false` on `== 0`): one instruction fewer each time it runs. `shr` and `and` both truncate to a long, so bit `k` is the same, for negative and `null` words too, and the result is an integer, so `equal`'s tolerance doesn't matter. `2^52` and below are literals the game reads back exactly (O4). Only when nothing else uses `b` or the shifted word: elsewhere `b` must stay the `bool` 0 or 1 (CODEGEN.md G2).
- **Sensed teams compared by id** (in `opt::peephole`). `sensor @team` gives an id, which becomes a `Team` by a `lookup` (MINDUSTRY.md W3). An `equal` or `notEqual` of that `Team` with a constant team, in an `op` or a branch, compares the id with the constant's instead, and the `lookup` goes once nothing else needs the `Team`. Not with `@derelict`: its id is 0, which `null` equals.
- Merge a block into its predecessor when the predecessor jumps only to it and it has no other predecessor.
- Remove unreachable blocks.

These remove the jump-only blocks lowering leaves (IR.md §8). The final instruction layout, such as which block falls through to which, is chosen by code generation, because the cost of a jump depends on the order of blocks in MLOG.

- **Tests that change nothing** (`simplify::skip_tests`). In `if x < 0.25 { 2 } else if x < 0.75 { 1 } else { 0 }`, tested with `!= 0`, both of the first two arms go to one place, and `x < 0.25` settles the second test the same way. So the first test goes: every way still makes the second, and the way that made both makes one fewer. A branch is dropped when one of its edges is the edge that the block on its other side would take, where that block has no instructions and only branches, and the first test settles the second (`Test::settles`): the same comparison, or an ordered one of the same operands, or of the same value with another constant. Both read `null` as 0, so a value that may be `null` needs no range. `equal` allows a tolerance, so it settles no ordered comparison: `x == 1 or x >= 1` keeps both.

**Decision O18: a short-circuit diamond of two `bool` values becomes `land` or `lor`** (`opt::logic`). Lowering gives `a and b` as branches (IR.md §8), so its value is a block parameter that receives a constant from each arm:

```
h:  branch equal p, true ? m : j(false)          h:  r = land p, q
m:  branch equal q, true ? j(true) : j(false)    →     jump j(r)
```

The diamond is replaced when the middle block has no instructions, no other predecessor, and both its edges go to the join; the three edges into the join differ only in one `bool` parameter, with constants on all three; and both branches only test a `bool` value against `true` or `false` in the sense that keeps it (`p == true` or `p != false`), so the value is the operand itself. A short circuit to `false` makes `land`, to `true` makes `lor`. Code generation writes `lor` as the bitwise `op or`, exact on the encoded 1 and 0 (IR.md I2, CODEGEN.md G3). Evaluating both operands is safe: they are values already computed, so nothing traps, has an effect or reads anything again.

Profitability: the operation is one instruction on every path, and every path through the diamond runs at least its first `jump`, usually the second and a `set` of the result as well. It is not applied:

- **When an operand needs an instruction of its own:** a comparison (`p and x < 3`), a `not` (`not p and q`), or code in the middle block. Each path of the diamond then runs one or two jumps, and tail duplication (CODEGEN.md G10) often removes the `set`s, so two or three operations would run more. Measured on programs that store such results, it did (about 10% and 30% more executed instructions), so only the free case is taken.
- **When the result reaches a `branch` or a `return`,** directly or through block parameters. The branches settle the test on each arm, and threading (O9) and code generation (CODEGEN.md G4) send each arm straight to its side; a returned value may be tested where the function is inlined.

In a chain `p and q and s`, the inner diamond becomes `land q, s` and the outer one, whose middle now has that instruction, stays a branch. The pass runs in the list of O3, just before control-flow simplification, so it sees the diamonds threading leaves, and again after inlining and storage selection.

---

## 7. Numeric range analysis

**Decision O10: interval analysis on SSA values, with branch refinement.**

- Each `number` value gets an interval `[lo, hi]` and an integer flag, as in IR.md I8. Constants, seeded ranges and the operators give intervals; block parameters join the intervals of their incoming arguments. At loop headers, an interval that keeps growing is **widened**, so the analysis always ends.
- Because SSA values have one range everywhere (I8), facts learned from a branch, such as `i < n` in a loop body, aren't stored on the value. Instead, a query asks for **the range of a value in a block**, and intersects the stored range with the conditions of the branches that dominate the block. `for i in 0..N` then gives `i` the range `[0, N − 1]` in the body.
- Ranges are used to remove bounds checks (IR.md §4.2), to allow loop-invariant motion of `elem` (O7), and by storage selection (STORAGE.md).
- Every arithmetic rule respects §2: a result that might be `null` (a division by a range containing 0, an overflow, `pow` of a negative base) has no range. A value with a range is therefore known not to be `null`.

As built:

- **A range is never infinite.** An operation whose bound would be infinite gets no range, since MLOG would hold `null`. So `x = x * 2` in a loop has no range, and `x + 0` stays (O4).
- **Operations see the ranges of their operands in their own block.** `i + 1` in the body of `while i < 10` gets `[1, 10]`, so the counter's range at the header converges to `[0, 10]` with no widening. A stored range is therefore true where the value is defined; a pass that moves an instruction to another block clears its range (O7).
- **Only a value that can't be `null` is narrowed by a branch.** `null < 10` holds, since `null` reads as `0`, so a test proves nothing about a value without a range, such as a parameter. `equal` and `notEqual` don't narrow the value they test, because of their tolerance.
- **A branch on an operation's result bounds its operand.** In the body of `while p * p <= 1023`, `p` is at most 31; the same goes for `x + k`, `k + x`, `x - k`, `k - x` and `c * x` with a positive constant `c`. This is used only when the operand and the result both have ranges, so neither is `null`: a `null` operand reads as `0`, and a result that overflowed is `null`, which passes `null <= 1023`. The derived bound is rounded outward by a few ulps of every magnitude involved, so it holds for the doubles MLOG computes; an integer result below 2⁵³ is exact, so there it is not rounded, and a strict comparison becomes the non-strict one with the next integer. `equal` bounds the operand too, by 10⁻⁶ more on each side unless both sides are integers.
- **Widening uses thresholds.** After the range of a parameter that a cycle goes through has grown twice, a growing bound jumps to the next constant the function compares or computes with (each constant `c` gives `c`, `c ± 1`, `⌊c⌋` and `⌈c⌉`), and past the last one the value gets no range. After 16 such steps it skips thresholds, twice as many each time but never the last, since an unrolled loop can leave hundreds of them. Growth doesn't count while a value defined in a block that strictly dominates the parameter's block is still changing: an inner loop's counter grows with the outer loop's until that one settles, and would otherwise be widened past a bound it reaches on its own (`m` in a sieve, bounded by `m <= limit` once `p` is). This still ends, because the values before a loop change finitely often, by induction on the nesting; past 100 sweeps growth always counts, as a backstop. Outside of cycles nothing is widened: a block that many ways lead to, as an unrolled loop leaves one, joins them all and is done.
- **Built-ins that are facts of the game have ranges** (`builtin_range`). `@links` and `@ipt` are Java `int` counts, so they get `[0, 2³¹ − 1]`, integer. `@time`, `@tick`, `@second` and `@minute` are the map's clock, which starts at 0 and only counts up (`Logic.java`, `GlobalVars.java`), so they get `[0, 2⁵²]`, not integer: in milliseconds, 2⁵² is over 100,000 years. So `floor(@time / 500) % 8` needs no check as an index. `@waveTime` has no range.
- **A remainder is less than its divisor**, also with fractions: `x % 16` for an `x` from 0 up is at most the last double below 16, so `floor(x % 16)` is at most 15.
- **A loop bound's range is a threshold.** A branch comparing with a value of known range adds that range's ends to the thresholds, so `for i in 0..@links * 10` keeps `i` bounded. Only values defined outside every loop, and only the ends themselves: their ranges come from no widening, so thresholds can't feed back into thresholds and the pass still settles. An end more than 2⁵¹ from 0 is left out: it comes from where a counter is taken to stay (2⁵²), and would move by a step each time the pass runs, as with `n + 1 < b` after a loop that counts `n` down.
- **Branch facts cross back edges.** A block entered through one edge of a branch, apart from back edges from blocks it dominates, keeps that branch's condition: a back edge is reached only through the block, so through that edge first, and SSA values don't change on the way. An inner loop's header so keeps the outer loop's `i < n`.
- **Ranges already on values stay true**, such as those lowering seeds on `for` counters (I8). Each result is intersected with them, so a pass only ever narrows a range, and reports a change only when it does.
- `sin` and `cos` are in `[-1, 1]` and `atan` within a quarter turn whatever they read, so those always have a range too; `sqrt` of a range from 0 up, and `len` of two ranges below 10¹⁵, far from where its floats overflow, have one.
- Bitwise results are always finite integers, `null` reading as `0`, so they always have a range: `[−2⁶³, 2⁶³]`, or `[0, c]` for `and` with an operand in `[0, c]`.
- **A counter keeps a range.** A header parameter that starts at a whole number within 2⁵¹ of 0 and only ever moves one way, by whole steps of at most 4,096, is taken to stay within 2⁵²: that is over 5·10¹¹ laps away, years on the fastest processor. So a counter compared with a bound of unknown range is still a whole number that isn't `null`, and starts where it starts. Where a loop's own test stops a counter is a threshold too.
- An `elem` whose indices are proven in range in its block is marked **unchecked** (IR.md §4.2): code generation emits no bounds test for it, and dead-code elimination may remove it.

**Decision O22: what ranges and remainders settle is folded** (`opt::ranges`). In the block where it stands:

- a branch or a comparison whose sides' ranges don't meet, or meet only one way, is decided. `equal` and `notEqual` are only told apart by at least 10⁻³, far over their tolerance;
- `min` and `max` of ranges that don't overlap are one of the operands; `x % y` with `|x|` always below `|y|` is `x`; `idiv x y` with `0 <= x < y` is 0; `floor` and `ceil` of an integer, and `abs` of a value never negative, are the value; `x & (2ᵏ − 1)` with an integer `x` in `[0, 2ᵏ)` is `x`. All need ranges, so no operand is `null`;
- a value may also be known to be `r` more than a multiple of `m` (`analysis::residues`): through `+`, `-` and `*` by constants, and where a loop's steps share a divisor. That settles `x % c` and `x & (2ᵏ − 1)` where `c` or `2ᵏ` divides `m`, and equality with a number of another remainder. In a body repeated for `i += 4` (O21), `i % 2` is a constant in each copy.

A branch that is decided becomes a jump, and the blocks only it reached are removed at once.

**Decision O20: a bounds check is proven one side at a time** (`Ranges.sides`). A range needs a value that can't be `null`; an index doesn't, because the game reads `null` as 0 in an index, in a comparison and in arithmetic alike. So the bounds of *the number a value reads as* are enough, and even a value loaded from an array has them after a test. They come from:

- the value's range (O10), and the branches that dominate the access: in `while row >= 0`, `col[row]` needs no lower test, whatever `row` is;
- `x - y` after a branch that showed `x >= y`: it isn't negative;
- `+`, `-`, `min`, `max`, `abs`, `floor`, `idiv` and `%` by a constant, up to 4 operations back: `x % 10` is below 10, whatever `x` is;
- a check of the same number or another that dominates it: once `a[i]` was checked, `a[i - 1]` is in range above, and the other way round, `a[i]` is in range below;
- a check that comes later in the same block, when nothing between them shows whether the program already stopped: with `a[i - 1]` and then `a[i]`, only the second tests the upper side.

An `elem` with both sides proven is marked unchecked. After storage selection, each `check` keeps the sides it still needs, and goes when that is none. A side left out is never used as a proof, so two checks can't each rest on the other. An `unsafe` access (SEMANTICS.md S20) proves nothing.

---

## 8. Trades of size for speed

These run in call lowering (`prepare_calls`), after inlining and before storage selection, so that constant indices they produce select elements statically. Each is followed by the passes above, to a fixed point. Their copies share one budget of IR instructions, set by the compiler's speed level (DECISIONS.md V8).

**Decision O12: full unrolling of loops with a constant trip count** (`opt::unroll`).

- The header has no instructions and branches on one of its parameters against a number constant, one side staying in the loop. The parameter enters from the one edge outside the loop as a number constant and, on every back edge, is `p + c` or `p - c` for the same constant `c`. The trip count is found by running the test and the step with the folder's arithmetic (§2), at most 256 times.
- The loop is **peeled** `n` times: copy `k` of its blocks stands for iteration `k`, its back edges going to copy `k + 1`, the last copy's to the original loop. `break` and `continue` keep their meaning, since each copy is the loop's own code. The counter enters each copy as a constant, so constant propagation folds each test, and the original loop, whose test fails on entry, becomes unreachable.
- A value defined in the loop and used outside it is first passed out through a new parameter of each block the loop exits to, so each copy passes its own. Where ways out of the loop join again, as a `break` that does something first (`if … { at = i; break; }`) joins the loop's normal end, the joining block gets a parameter too. These are the blocks of the exits' iterated dominance frontier, and only those that lead to a use get one.
- Innermost loops first: an outer loop is unrolled with its inner loops already unrolled, and only if `n` times its size fits the remaining budget.

**Decision O13: a join that receives a constant is duplicated** (`opt::joins`). A block with several predecessors, at most 24 IR instructions, not a loop header, whose values are used only in the block or passed on by its terminator, is copied for an incoming edge that passes a constant to a parameter the block computes or branches with. Only printing it doesn't count: the copy would run as many lines, and a loop that prints a word chosen among constants, unrolled, would double its paths with every lap. The copy, with one predecessor, folds: `c[classify(i)] += 1`, with `classify` inlined to an `if` chain returning constants, becomes one statically selected element per arm, so the array needs no keyed or memory storage. A join whose values are used further on is copied too when it has no instructions and the constants decide its branch, so that the copy is only a jump: its values are first passed on through parameters, as in O12. A type's `next` gives an `Option` like this, `None` on one way and `Some` on the other, which the loop then tests. Without that test, `for x in e` over such a type is a loop like one written by hand, and a counted one if `next` counts (O21). One join is copied at a time and the function optimized again, so each copy sees what the last one folded. After 32 rounds, twice as many are copied in each round (`SINGLE_JOINS`): the joins of an unrolled bisection double with every step.

**Decision O15: work on one small integer is tabulated** (`opt::tabulate`). On build 160, `read v "<codes>" x` gives character `x` of a constant string in one instruction (STORAGE.md M8). So, at the end of storage selection:

- Two or more pure operations that depend on nothing but `x`, an integer proven in `0..1023` (O10), become one read, when each result is a `bool` or an integer from 0 to 65,535. `(b * b + 3) % 11` with `b` in `0..15` is a string of 16 characters. A read of a constant string by such an index is an operation like any other, so a table of a table is one read.
- Tests of `x` whose every arm does nothing but pass constants to one block (`match month { 1 => 31, 2 => 28, … }`) become a read for each parameter.

The compiler computes each character with the folder's arithmetic (O4), and only with operations exact in both: no trigonometry, logarithms, `angle` or `len`, `pow` only of integers with an exact result, shifts only by 0 to 63. It must save at least 8 estimated steps a run, since a program's first string costs a few on the first run (CODEGEN.md G9). The strings made hold at most 4,096 characters in all, those that save the most first. Loops are unrolled and joins duplicated before, as they may settle the same work at compile time.

**Decision O19: a loop that shifts its values repeats its body** (`opt::unroll::repeat_shifting`). `let t = a % b; a = b; b = t;` hands `b`'s value on to `a`, a copy on every pass. With the body written twice, the second copy reads `b` and `t` where the first read `a` and `b`: the variables trade places, and after two passes each is back where it started, so nothing is copied.

- A header parameter is *handed on* when every back edge passes it to another of the header's parameters. Such parameters form chains, which end in a value the pass computes, and rings (a swap). The body is repeated as often as the least common multiple of their lengths: 2 for a gcd or Fibonacci's numbers, 3 for `a, b, c = b, c, a + b + c`.
- Every copy keeps the loop's tests, so the loop may end after any pass. Values used after it leave as in O12.
- Innermost loops only, after O12 and O13, with what they leave of the budget, and when the copies add at most 64 IR instructions. All such loops are changed at once, before the function is optimized again: unrolling an outer loop can leave a hundred copies of one. A chain that ends in a parameter the loop never changes is left out, as no number of copies saves anything there.

**Decision O21: a counted loop makes one test for several laps** (`opt::counted`). `for i in 0..n { … }` tests `i < n` on every lap. With its body written `k` times, a lap of the new loop tests `i < n - (k - 1)` once and does `k` laps' work; the loop as it was follows, for the up to `k - 1` laps left over.

- The loop's header has no instructions and branches on `i cmp bound`: `i` a counter whose range is of whole numbers within 2⁵² (O10) and that moves by the same whole step, of at most 4,096, on every back edge, and `bound` not changing in the loop. `<`, `<=`, `>` and `>=` count, up or down.
- **The one test holds for any bound.** For a whole `i`, `i < b - a` with a whole `a` implies `i + a < b` for every double `b`: the subtraction rounds monotonically, `null` reads as 0 on both sides, and a fraction only makes the test stricter. For `<=` this needs `b` to be whole; where that isn't proven, the test is the strict `<`, and the loop left over does the lap in question.
- `break` and `continue` keep their meaning: each copy is the loop's own code (O12). Only the counted test goes.
- **How often** is chosen between 2 and 16 to run the fewest tests by the estimate of its laps (CODEGEN.md G11), the leftover laps included, and the work that the copies settle taken off: a value handed on (O19), values that come back after some laps, and `i % c` or `i & c` where the copies' step is a multiple of `c` (O22). The copies of one loop add at most 200 IR instructions.
- When the laps are constant but too many to unroll, so are those left over, and O12 unrolls them.
- **Values that cycle.** Where a loop isn't counted, its header's parameters are followed with constants for up to 16 laps (`unroll::cycle`): in `sign = -sign`, `up = not up` or `phase = (phase + 1) % 3` they come back, and the body is repeated that many times, each copy knowing them. O19's limits hold, with 200 IR instructions in place of 64.
- Innermost loops only, the ones estimated to run the most first. The copies take lines that jump tables (STORAGE.md M10) or tail duplication (CODEGEN.md G10) might use better, so each speed level is compiled with and without them (DECISIONS.md V8).

**Decision O24: what constants decide is run while compiling** (`opt::evaluate`). A run starts at one point of a function, at an instruction or on the edge into a loop, and goes the one way that constants decide: round loops, into calls, recursive ones too, and with the arrays that it writes. `print(fib(15))` is so `print 610`, and a loop that fills a table leaves a table. Where a loop or a call is behind it, what is left of the run takes its place:

- The operations of the world that it passed, in order, then a `store` for each element it wrote that something still reads, and a jump to where it ended with the last value of each of its values.
- **Where it ends.** Before a branch that constants don't decide; a check that fails or isn't settled, so an index out of range stops the program where it did; an operation without an exact result (O4); an element whose value isn't known; and a call that does more than compute. Inside a loop or a call it can't end, so the run goes back to the last point where it could, such as before that loop.
- **How long.** A run takes at most 1,000,000 IR instructions when the program is first optimized, and 100,000 when a function is optimized again, and all the runs of one search at most 4 times that. Calls go at most 10,000 deep. Recursion that never ends so stays, and stops in the game where the stack is full.
- **What it may leave.** No more stores than the instructions it takes the place of, as the 1,000 lines are few. Two things allow more: an array that is constant from there on, which storage keeps in a string (STORAGE.md §5.8), and, before unrolling, the room of 512 instructions that the speed level still has.
- Outer loops are tried before inner ones, after the passes of §1, and again after each run. A function that nothing calls any more is dropped, and with it the stack that a recursive one would need (CALLS.md §3).

A program that only works on constants is so run whole. A benchmark needs a value that the compiler can't know, such as `@links` or `@tick`.

**Decision O25: a fact of a building is sensed once** (`opt::readings`). A `sensor` reads the world, so two of them stay two: the program may be there to see a change. Some properties of a `Building` don't change while it stays in its place: `@x`, `@y`, `@type`, `@size`, `@maxHealth`, `@liquidCapacity` and `@powerCapacity` (`catalog::FIXED`). So the last reading of one does for the next:

- **Only on ways that take no time.** A unit or a conveyor may carry a building off, and a link may come to name another. A reading is known until a loop starts or goes round, a call, a `wait`, a `show_message` (which waits for its turn), a wait for a helper processor (CALLS.md C7), or an operation by which a unit picks up or puts down a load. Within that, both could have been read in the same tick, which a program can't tell apart. A `while true` that follows a building so senses it on every lap.
- **On every way.** Where ways join, a reading is known if all of them have the same one. No reading moves, so none is made that the program wouldn't make.
- **Not `@itemCapacity`**: a core's grows with the containers next to it, which give the core's, and a unit factory's follows the rules of the map. Nor anything of a `Unit`, which moves. Content is another matter: its `sensor` is `pure` (MINDUSTRY.md W9).

**Decision O26: an element is found and read once where ways and laps share it** (`opt::carry`, `opt::rotate`). In `while lo < hi { let s = a[lo] + a[hi]; … }` each lap moves one of the two indices, so one of the two elements is the one read a lap ago. No single value holds it on every way into the body, so value numbering (§3) and load elimination (§4.1) can't reuse it. Here the ways that have an element's value, or the name it is kept by, pass it to a new parameter of the block, and only the other ways find or read it. Runs once, after storage selection, as only then an element is a name to find (`lookup`, `sensor`) and a `read`.

- **What is the same element.** Two indices are if they are the same expression of the same values, where `i + 1` a lap ago is `i` now if `i` went up by 1. Whole numbers whose sums are exact (within 2⁵³) are added up; any other index is only the same as itself. Over an edge into a block, the block's parameters stand for what the edge passes.
- **A loop's test is copied to each way back** first, where the loop's header is only a test with at most 4 instructions before it, and has at most 8 ways back. The body is then entered from its test, so nothing is read on the lap that ends the loop. It is kept only where something is reused.
- **Only for less.** What a way doesn't have, it computes where the block would have, and only where every way on from the block needs it, so no path finds or reads more elements. Each new parameter may cost a `set`, so one is added only where a way that has the element saves more instructions than it adds parameters. An element in a variable of its own, whose index is constant, isn't passed on.
- **From lap to lap.** Into a loop's body, a lap before must have the element: what only the way into the loop knows, such as the name of `a[0]`, saves something once, and computing the others at the end of each lap takes a jump there. Where a lap passes something on already, that comes along.
- **Whatever might write the element ends its reuse**: a `store` through an index that may be the same, a copy of the whole array, a call that writes it. After a `store` to a keyed element, its value is what was stored; not in a memory block, which gives back a number for `null`.
- **Bounds checks stay where they are** (O20), and no read moves before a check or a call: an index out of range stops the program where it did.
- **The estimate chooses** (CODEGEN.md G11). Passing values on takes `set`s where they can't share a variable, and lines, which jump tables (STORAGE.md M10) and tail duplication (CODEGEN.md G10) might use better. So a program in which something is reused is generated with and without it. Of 77 random loops that reuse an element, 6 run up to 5% more instructions before tail duplication, and all together 4% fewer.

## 9. Summary of decisions

| #   | Topic                    | Decision                                                                         |
|-----|--------------------------|----------------------------------------------------------------------------------|
| O1  | Objective                | Minimize executed instructions; cleanup passes never grow the IR; size-for-speed trades are budgeted by the 1,000-instruction limit |
| O2  | Cost model               | Every `op` is one MLOG instruction; rewrites pay only by removing instructions    |
| O3  | Pass structure           | Passes run to a fixed point; the verifier runs after each pass in tests          |
| O4  | Constant folding         | Fold with MLOG's confirmed semantics (§2); never fold a result that would be `null`; `x + 0` and `x * 1` only for values proven non-`null`, or where every use reads `null` as 0, as `move` and `spawn_unit` do |
| O5  | Load/store elimination   | Forwarding, redundant loads, dead stores (across blocks), dead arrays, unread elements and arrays overwritten before a read, on the IR aliasing rules |
| O6  | Calls                    | Per-function summaries of which array parameters a function writes and whether a call to it might not come back, from its body |
| O7  | Loop-invariant motion    | Only with an existing preheader; hoist pure code and, after storage selection, `slot`, `address` and `key`; hoist `elem` only when its indices are proven in range at the preheader, `load` when the loop writes nothing to its array |
| O8  | Strength reduction       | Only for induction variables, and only when the instruction count drops; built for a counter used by one multiply and constant tests |
| O9  | Control flow             | Branch folding, jump and branch threading, branches on stored comparisons and on one shifted bit, sensed teams compared by id, tests that change nothing dropped, block merging, unreachable-block removal |
| O10 | Range analysis           | Finite intervals on SSA values, widening with thresholds once outer values settle, branch refinement by query (also through `x * x`, `x ± k`, `c * x`); proven `elem`s marked unchecked; counters keep a range, and so do `sin`, `cos`, `atan`, `sqrt` and `len` |
| O11 | Removing calls           | Only when the summary says the call has no effect and surely comes back          |
| O12 | Unrolling                | Peel loops with a constant trip count (at most 256) within the speed level's budget; innermost first |
| O13 | Join duplication         | Copy a small join into a predecessor that passes it a constant it computes with, not one it only prints; one that is only a test the constant decides also where its values are used further on |
| O14 | Constant chains          | `(y ± c1) ± c2` and `(y * c1) * c2` become one step when one rounding equals two: integer ranges within 2⁵³, or a power-of-two factor; `\|`, `&` and `^` chains when `y` and the constants are within `[-2⁵³, 2⁵³)` |
| O15 | Tabulation               | Two or more exact pure operations on one integer in `0..1023`, and tests that only choose constants, become one `read` of a constant string (build 160) |
| O16 | Floor of a quotient      | `floor(x / d)` becomes `idiv x d` when `x / d` is surely finite: `d` never `0`, and `\|d\| >= 1` or the dividend's range can't overflow |
| O18 | Logical operations       | A short-circuit diamond of two `bool` values, tested by no branch or return, becomes one `land` or `lor` |
| O19 | Shifting loops           | Repeat the body of an innermost loop that hands values from one variable to another, so no pass copies them |
| O20 | Bounds checks            | Each side proven on its own, for the number the index reads as: branches, `x - y` after `x >= y`, `% c`, checks before and right after it |
| O21 | Counted loops            | Repeat the body 2 to 16 times behind one test, the loop itself doing the laps left over; also loops whose values come back after some laps |
| O22 | Settled by ranges        | Fold branches, comparisons and operations that ranges or remainders decide; counters are taken to stay within 2⁵² |
| O23 | Sinking                  | Compute a pure value only on the paths that use it, where that runs less often; in up to 6 places within the budget |
| O24 | Constant runs            | Run what constants decide while compiling: loops, calls and the arrays they fill, up to 1,000,000 instructions |
| O25 | Facts of a building     | Sense `@x`, `@y`, `@type`, `@size`, `@maxHealth`, `@liquidCapacity` and `@powerCapacity` once, on ways without a loop, a call or a wait |
| O26 | Elements across laps    | Pass on the name or value of an element that some ways into a block have, and find or read it only on the others; loop tests copied to each way back for it |
