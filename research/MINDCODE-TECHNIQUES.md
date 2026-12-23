# Mindcode's under-documented techniques, and what Mist can take from them

A companion to `research/OPTIMIZER-RESEARCH.md`. That report worked from Mindcode's documentation; this one works from its **source** (Mindcode 3.21.5, `compiler/optimization`, `compiler/postprocess`, `logic/arguments/arrays`). It looks for techniques that are undocumented, documented only in passing, or hidden inside a weak design.

Every claim about Mist was checked by compiling a probe. The probes are in the scratchpad (`probe/p4`, `p8`, `p9`) or are the examples. Nothing in `src/` was changed.

---

## Summary

The first report already covered rotation, threading through constants, `select`, dispatch, print merging and the speed budget. This study found **15 further techniques**.

**Six help Mist today, with no game-build question:**

| # | Technique | Mindcode source | Mist evidence | Saves |
|---|-----------|-----------------|---------------|-------|
| A1 | Hoist argument and return-address `set`s out of loops | `LoopHoisting.java` 89–110 | p4: `set _v5 3; set _v6 4; set _ret1 28` run every iteration | 3 of 19 per iteration (16%) |
| A2 | Leave a parameter off the stack when the recursion passes it unchanged | `StackOptimizer.java` 99–117 | p9: `limit` saved and restored at every level | 4 per recursion level |
| A3 | Use `op land` / `op or` for `and` / `or` on ready `bool`s | `BooleanOptimizer` ("pure boolean expressions") | p8: `b1 and b2` takes 8 lines | 8 lines → 1; 4–5 executed → 1 |
| A4 | `floor(x / c)` → `idiv x c` | `ExpressionOptimizer.java` 233–252 | p8: three `div` + `floor` pairs | 1 per occurrence |
| A5 | A keyed element with a constant index becomes its variable | `ExpressionOptimizer.java` 328–338, 413–417 | p3: `read _v0 @this "multi-press"; print _v0` | 1 per constant read |
| A6 | Sink the consumer of an `if` value into each arm; one speculative copy | `IfExpressionOptimizer` (documented, missed before) | p1, p2 | 1 line, and 1 executed per path |

**Four are cheap to add and widen what other passes can prove:** A7 ranges for built-ins, A8 sound reassociation, A9 the team category, and A10 a build guard.

**Five more:**

- **Call follow-ups:** A11 call-return threading and A12 skipping an argument the static frame already holds.
- **Build-gated array dispatch:** A13 instruction injection and A14 branch order.
- **Array size:** A15 loops for large array initialization.

Found later: **A16**, plain indices for keyed arrays that share a category.

From Mindcode's **weak spots**, three ideas are worth more to Mist than to Mindcode:

1. **Do soundly what Mindcode does unsoundly.** Reassociation, reciprocals, condition folding and `round` all become exact once ranges prove the edge cases away (§C).
2. **Apply, then measure.** Mindcode's speed mode predicts each trade's cost and admits the prediction is often wrong. Mist can try a trade on a copy, run its passes, and keep it only if the count drops (§B.1).
3. **Fall back to size when over the limit.** Mindcode switches to its size goal automatically; Mist reports an error (§B.2).

---

## A. Techniques

### A1. Hoisting fixed-register copies out of loops

**Mindcode.** `LoopHoisting` works on MLOG *variables*, after calls have been lowered. An instruction moves out of a loop when:

- no argument of it is a loop variable;
- it writes nothing the loop has already read; and
- no function called in the loop writes its output (`getFunctionWrites`).

So argument `set`s with invariant values and the return-address `setaddr` of a call in a loop are hoisted. Its loop unroller then has to find "hoisted SETADDRs" again (`LoopUnroller.java` 213, 409). The documentation never mentions calls.

**Mist.** Mist's LICM runs on SSA, before calls exist. Argument copies into the callee's frame and `set _ret1 N` only appear at code generation, so they are never hoisted. In p4 (`for i in 0..10 do { t += dist(i, 0, 3, 4); }`):

```mlog
22 set _v3 _v0       ; i: varies
23 set _v4 0         ; written by dist (op sub _v4 …): stays
24 set _v5 3         ; dist never writes _v5: hoistable
25 set _v6 4         ; hoistable
26 set _ret1 28      ; only this call site in the loop: hoistable
```

**Rule for Mist.** At code generation, after names are known, a `set X v` in a loop can move to the preheader when all of these hold:

- `v` is a constant or a name not written in the loop;
- `X` is written nowhere else in the loop, including by callees, through the names (STORAGE.md M7) of every function reachable from the loop;
- `X` is not read in the loop before this `set`.

`_ret<n>` qualifies when the loop contains exactly one call to `n` and no call that might re-enter it.

**Effect.** p4's loop goes from 19 to 16 executed per iteration. Size is unchanged.

### A2. Unchanged parameters skip the stack

**Mindcode.** `StackOptimizer`, third rule: for a function that isn't mutually recursive, a parameter the function never writes doesn't need a push or pop. It is passed to the recursive call unchanged, so the callee's frame already holds the right value when the call returns.

**Mist.** CALLS.md C5 saves every value live after the call. In p9 (`walk(d + 1, limit)`), `limit` is `_v2`; the call passes `_v2` to `_v2`, and nothing in `walk` writes `_v2`. Yet lines 17–18 and 27–28 save and restore it.

**Rule.** A value `v` live after a re-entering call needs no save when:

1. the call passes `v` as the argument for the parameter whose name is `v`'s name;
2. no instruction in the cycle writes that name except the parameter copy itself. M7 may give a dead parameter's name to another value, so check the names, not just the IR. The simplest form is to keep the parameter's name reserved in recursive functions; it costs at most one variable.

**Effect.** 4 instructions per recursion level in p9, and 2 slots of stack depth, which also makes the bounded-depth proof cheaper.

### A3. `and` / `or` of ready bools as one `op`

Mindcode documents this as "pure boolean expressions". The first report missed it because no probe exercised it. In p8:

```mlog
14 op greaterThan _v1 _v0 3
15 op lessThan _v2 _v0 10
16 jump 19 equal _v1 1        ; b1 and b2: eight lines of branches
17 set _v1 0
18 jump 23 always
19 jump 22 equal _v2 1
20 set _v1 0
21 jump 23 always
22 set _v1 1
```

Both operands are already computed, effect-free values, so this is `op land _v1 _v1 _v2`.

**Encoding.** A Mist `bool` is always 0 or 1 (IR.md I2), so `land` gives 0 or 1 exactly, and so does bitwise `or` on two bools.

**Rule.** When the right-hand side of a short-circuit `and`/`or` is a value with no effects and no traps that is already available (or costs at most one `op` to compute), lower it to one `op`. It is a peephole on the diamond that lowering produces, and it needs no `select`, so it works on every build.

### A4. `floor(x / c)` → `idiv x c`

**Mindcode.** `ExpressionOptimizer` merges a `div` (or a `mul` by a literal, through its reciprocal) and a following `floor` into one `idiv`.

**Exactness.** The game computes `idiv` as `Math.floor(a / b)`, which is the same double operations as `floor(div)`. The rewrite is therefore exact, except where the `div` gives ±∞ or NaN:

- `floor(null)` is 0;
- `idiv` produces `null`.

That happens only for `c = 0`, or for `|c| < 1` with a huge `x`.

**Sound rule.** Rewrite when `|c| ≥ 1` (a constant), or when ranges prove `x / c` finite.

- Mindcode's `mul` form uses `1/c`. It is exact only when `c` is a power of two, which in Mist is already the `x * 0.5` case.
- Both forms appear in p8.

The rewrite is not available for an index: Mist truncates indices with `trunc`, not `floor`.

### A5. A keyed element at a constant index is just a variable

**Mindcode.** `read x @this "name"` → `set x name`, and `write v @this "name"` → `set name v`. Mindcode keeps this at its `advanced` level, because naming the variable creates it.

**Mist.** Mist declares every keyed name anyway (STORAGE.md M5), so for Mist this is always safe. In p3 the constant-index accesses are emitted as `read _v0 @this "multi-press"`.

**Rule.** In storage selection, give a constant index on a keyed array the static place `Var(content name)`, as for a scalarized slot. The assembler takes a dashed name as a variable, since `parseDouble` fails on it. Ordinary coalescing then removes the copy: `print multi-press`.

**Effect.** 1 instruction per constant read; writes become `set`, at no cost.

**Built** in code generation (STORAGE.md §5.3, CODEGEN.md §3.2). The read is left out where the very next line uses the value.

### A6. Sinking an `if`'s consumer, and the speculative copy

Mindcode's `IfExpressionOptimizer` does two things here. Its documentation describes them; the first report missed them.

**Instruction propagation.** When a value `if` feeds one instruction, `print(if c then {"a"} else {"b"})`, that instruction is placed in each arm in place of the copies:

| | Lines | Executed per path |
|---|---|---|
| Before | 5 (`jump`, `set`, `jump`, `set`, `print`) | 3–4 |
| After | 4 (`jump`, `print`, `jump`, `print`) | 2–3 |

In Mist's terms, a block parameter used by exactly one instruction at the start of the join block is replaced by duplicating that instruction into each predecessor. It never grows the program when every predecessor edge carried a copy.

**Forward assignment.** When the two edges of a branch copy different values into a block parameter, emit one copy *before* the branch, and keep only the other edge's copy. In p1:

```mlog
set _v1 20
jump 6 notEqual _v0 1
set _v1 10
```

This saves 1 line at the same speed on average. It is legal when the branch doesn't read the parameter's name; G5 parallel copies already compute that. It fits code generation's edge-copy placement (G4).

### A7. Ranges and non-`null` facts for built-ins

**Mindcode.** `builtin-evaluation` folds stable built-ins. More usefully for Mist, it treats non-volatile built-ins as values.

**Game source.**

- `@links` is set by the processor as `links.length` (`LogicBlock` 425): an integer ≥ 0, never `null`.
- `@ipt` is an integer from 1 to 1000.
- `@thisx`, `@thisy`, `@mapw`, `@maph` are integers ≥ 0.
- `@time`, `@tick`, `@second`, `@minute` are numbers ≥ 0.
- `@server`, `@client` are 0 or 1.
- `@itemCount`, `@blockCount` and the other counts are integers.

**Mist.** `builtin(@links)` has no range, so `x * 1 + 0` stays (p8, lines 24–25), and so do `x + 1 + 2` (A8) and the bounds checks on `for i in 0..@links`.

**Rule.** Seed these ranges at lowering, as `for` counters are seeded (I8). This costs nothing and unlocks O4's identities and A8.

### A8. Reassociating constants, soundly

**Mindcode.** `OptimizerExpressionEvaluator.extendedEvaluate` folds two-instruction chains: `(x+c1)+c2`, `(x−c1)+c2`, `(x+c1)−c2`, `(x−c1)−c2`, and the same for `*` and `/`. This is undocumented and **unsound** for doubles: with `x = 0.1`, `(x + 0.1) + 0.2` is not `x + 0.30000000000000004` in general. Its `normalize` also replaces `x / 0.1` with `x * 10`, which is not exact either.

**Mist.** In p8, `x + 1 + 2` takes two `op`s.

**Sound rule.** Fold `(x ± c1) ± c2` to `x ± (c1 ± c2)` when:

- `x`'s range is integer and finite;
- every intermediate value and the result are within 2⁵³ in magnitude.

Then both forms are exact. `*` folds under the same rule; `/` does not fold. This fits the peephole pass, using the range analysis. With A7, `@links + 1 + 2` folds. The common source is address arithmetic: `k·(i+1)+j`, and `(m − 1) / 2` after inlining.

### A9. Teams: a fifth `lookup` category

`GlobalVars.lookableContent` includes `team`, and `lookupContent(team, i)` returns `Team.all[i]`. Seven teams have names that work as variable names: `derelict`, `sharded`, `crux`, `malis`, `green`, `blue` and `neoplastic`. The other 249 are `team#N`, and `#` starts a comment in MLOG, so those can't be declared.

Mindcode's lookup arrays use teams. Mist's `CATEGORIES` has only `item`, `liquid`, `block` and `unit`. Adding `team` gives one more keyed array of up to 7 elements, or 7 more stack slots, before a program runs out of categories.

### A10. A build guard, for soundness

Mindcode's `target-guard` emits one instruction, `jump 0 lessThan @blockCount 262`. On the wrong game build the program then spins on line 0 instead of running with wrong assumptions.

Mist has exactly this risk: keyed arrays and the keyed stack depend on the `lookup` order of `content/v8.json`, whose build isn't named. The `@<category>Count` built-ins exist (`GlobalVars` 172).

**Rule.** When the program uses a keyed category, emit `jump 0 notEqual @<category>Count <n>` for it. The guard can share the first-run guard, so it costs nothing per run. The same mechanism would gate `select`, object memory and `read @counter` (OPTIMIZER-RESEARCH §1.2) on a feature the guard can detect.

### A11. Call-return threading

**Mindcode.** `JumpThreading`, at the `advanced` level, does two things:

- When a call is directly followed by an unconditional jump, the call's return address becomes that jump's target, and the callee returns straight there.
- A jump to a call instruction goes straight to the function.

**Mist.** A call whose result copies are gone (with result coalescing, OPTIMIZER-RESEARCH §4.4) and which ends an `if` arm is `set _ret L; jump f`, followed by `jump join`. Setting `_ret` to `join` saves 1 executed instruction per call. In the code generator this is a label substitution.

### A12. Skipping an argument the frame already holds

**Mindcode.** `DataFlowVariableStates.valueSet` (lines 322–330) drops a `set` into a parameter when data flow proves the parameter variable already holds that constant. This is static frames used as a cache.

**Mist.** Mist's frames are static too (C4), so after one call `dist(…, 3, 4)`, `_v5` and `_v6` still hold 3 and 4 if nothing writes those names. A1 covers the loop case. This covers straight-line repeated calls. It needs a forward "known value of each name" pass after naming. The A1 analysis supplies it.

### A13. Instruction injection into `@counter` tables (build-gated)

Mindcode's array documentation describes this; its code lives in `logic/arguments/arrays` (`*InlinedArrayConstructor`). Mist's version:

**Read-modify-write.** For `a[k] += x` on a small scalar array, each table branch is the whole update:

```mlog
read @counter "<\uXXXX per element>" k
op add _a0 _a0 x
jump end
op add _a1 _a1 x
…
```

That is 3 executed instructions (2 for the last branch). Mist's keyed form takes 5 (`lookup`, `sensor`, `read`, `op`, `write`, as in p3) and needs declarations.

**Two arrays at one index.** `a[i] = b[i] + q` injects as `op add _a_k _b_k q` per branch.

Out-of-range indices fall through to the first branch, so Mist keeps its proven-or-checked bounds rule.

This is a new storage strategy for small arrays whose accesses are dominated by read-modify-write. Without `read` into `@counter`, `op add @counter @counter k` gives the same table at one more executed instruction.

**Built** for arrays of at most 8 elements with every index proven, as a rewrite of the IR before storage selection rather than a strategy of its own (STORAGE.md M9). An unproven index isn't split.

### A14. Branch order in tables

With text dispatch the branches can go in any order. The last branch needs no `jump end`. Mindcode reverses inlined tables so that element 0, the most often used, is last. For constant arrays it puts the branch serving the most elements last.

For Mist's `match` dispatch (OPTIMIZER-RESEARCH §4.6): put the arm with the most variants, or the `_` arm, last. It also falls through on an out-of-range index.

### A15. Large array initialization as a loop

Mindcode's `array-iteration-threshold`, default 25, compiles array assignment and initialization of 25 or more elements as a loop, even under the speed goal.

Mist unrolls: 8_primes spends 100 lines on `write 0 bank1 k`. A loop takes 4 lines and runs 301 instructions once per run. As a static rule ("an array of 25 or more elements initializes by loop"), it is a size win that O1 allows. The reverse trade belongs under the budget.

### A16. One array to a content category, with nothing to add

**Mindcode.** A lookup array has a whole category to itself (`LookupArrayConstructor`), so its index goes into `lookup` as it is.

**Mist.** Arrays that shared a category were interleaved, at content index `k·i + j`. Every access then took an `op mul`, often an `op or` to truncate first, and an `op add` for all arrays but one: 17% of the steps of `merge-sort` and 16% of `flood-fill`.

**Rule.** Place the arrays one after another instead, the one used most at base 0, where it needs no arithmetic. The others read their content index from a constant string, as text dispatch reads an address: one step that truncates the index and checks its bounds too.

**Built** (STORAGE.md §5.3).

---

## B. Framework lessons, including from Mindcode's weak spots

### B.1 Apply, then measure, instead of predicting

**Mindcode's weakness.** Its documentation says Mindcode "is unable to include the effects of static optimizations when computing dynamic optimization effects". It also recommends raising `instruction-limit` by hand because the optimizer is "too pessimistic". Each candidate's `cost()` and `benefit()` are predicted from the code before the trade.

**What Mist can do instead.** Mist's programs are under 1000 instructions and its passes are fast. For each speed candidate (inline a call, unroll, rotate, duplicate a return):

1. clone the function;
2. apply the trade and run the full pipeline through code generation;
3. measure lines and weighted executed instructions with the existing estimator;
4. keep the clone only if the trade pays.

This is exact where Mindcode estimates, and it captures the folding that follows inlining. For example, `dist(1,2,3,4)` becomes one `print`, which predicted costs miss.

### B.2 Fall back to size automatically past the limit

`OptimizationCoordinator` calls `setSizeGoalForced(availableSpace < 0)`. When the program is over the limit, every region switches to the size goal. It also reserves the stack's size from the budget (`computeStackRequirement`).

V8 currently fails with a report. Its own "Later" note says that past the limit the compiler should undo inlining and pick smaller storage. Mindcode shows the mechanism: the same list of candidates, ranked by size saved.

### B.3 Exclusive alternatives: upgrading within a group

`selectActionForSpeed` walks the actions in order of efficiency. For a group of mutually exclusive alternatives (several jump-table layouts for one `case`), it remembers the cost of the last member it considered and lets a later member of the group, with more benefit, *replace* it if the difference still fits. This is a cheap knapsack approximation.

Mist will need it for storage strategies, where an array has several layouts, and for `match` lowering (chain, jump table, text dispatch).

### B.4 Weights

Mindcode's weights are crude:

- ×½ for each `if` arm;
- ÷n for each `case` arm;
- ×25 for a loop of unknown trip count;
- a function weighs the sum of its call sites.

Mist's estimator uses ×10 per loop level. Mist can do better than both: ranges give exact trip counts for many loops (`for i in 0..N`, and counters with ranges). A function's weight should be the sum of the weights of its call sites, which Mist's report doesn't compute today ("doesn't follow calls", CODEGEN §9.2).

---

## C. Mindcode's unsound tricks, and their sound Mist versions

| Mindcode | Why it's unsound | Sound Mist version |
|----------|------------------|--------------------|
| `(x+c1)+c2` → `x+(c1+c2)` and friends | Double rounding | A8: integer ranges, within 2⁵³ |
| `x / c` → `x * (1/c)` when the literal is shorter | `x/0.1 ≠ x*10` | Only when `c` is a power of two (no gain in MLOG); skip |
| `floor(x * c)` → `idiv x (1/c)` | The same | A4: `floor(x / c)` with `|c| ≥ 1` |
| `floor(x + 0.5)` → `round x` | `Math.round(0.49999999999999994)` is 0, but `floor` gives 1; large values saturate | Only when ranges prove `x + 0.5` exact and `|x| < 2⁵²`; low value |
| `y + 1 >= 2` → `y >= 1` (condition folding) | Overflow to `null` | Range-proven (OPTIMIZER-RESEARCH §4.9) |
| `max(x, x)` → `x`, `x - x` → `0` | `null`, or an object, becomes a number | O4 already handles `x - x`; `max(x, x)` → `x` only with a range |
| `unsafe-case-optimization` | Trusts the programmer | Enum and type facts prove it (OPTIMIZER-RESEARCH §4.6) |

---

## D. Looked at and set aside

- **Atomic sections** (`AtomicBlockResolver`, 561 lines). They use `wait` to start a section on a tick boundary, so that N instructions finish within one tick at a known `ipt`, and merge neighbouring sections. This is a language feature for coordinating processors, not an optimization. It is worth remembering if Mist adds shared memory between processors.
- **`zero-wait-yields`.** Since build 155, `wait 0` yields; this is confirmed in `WaitI` for 160. It matters only if Mist exposes a `yield`.
- **`noop` padding for jump targets that can't be encoded** (`FinalInstructionResolver.calculateAddresses`). This is only for builds without `\uXXXX`; build 160 can encode any address.
- **`sortVariables`, replacing unused outputs with `0`, `POSTFIX_SWITCHING`.** These are cosmetic or don't apply: Mist's names already reuse variables.
- **The data-flow optimizer's machinery** (isolated copies for the first pass through a loop, label states for breaks). It rebuilds what SSA gives Mist directly.

---

## E. Where these fit in the earlier order

1. **Correctness:** C1 and C2 from OPTIMIZER-RESEARCH, unchanged, plus **A10** the build guard, which protects the keyed tables.
2. **Static wins, never larger.** Add **A3, A4, A5, A6, A7, A8, A2** and **A15** to rotation-with-folded-guard, branch threading and the peephole stage. Each is local, and each is measured above.
3. **Code-generation passes on names:** **A1, A11, A12.** One "known value per name" analysis after naming serves all three.
4. **Build-gated:** **A9**, then A13 and A14 together with `select` and dispatch.
5. **The budgeted mode**, built as apply-then-measure (B.1), with the automatic fallback to size (B.2) and group upgrades (B.3).
