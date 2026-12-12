# Mist optimizer: research against Mindcode and the Mindustry runtime

Status: research only. Nothing in `src/` has changed. Sources:

- **Mindcode** 3.21.5 (`./mindcode/`): its 22 optimizer documents and `OptimizationPhase` / `OptimizationCoordinator`.
- **Mindustry** build 160.7, through the `mindustry-client` fork: `LExecutor`, `LVar`, `ConditionOp`, `LogicOp`, `LAssembler`, `LogicBlock`, `MemoryBlock` and `BuildingComp`, plus Arc's `Strings.parseDouble`. The fork's `LExecutor.java` is byte-identical to [upstream's at v160.7](https://github.com/Anuken/Mindustry/blob/v160.7/core/src/mindustry/logic/LExecutor.java).
- **Mist's own output**: every example, and probe programs in the scratchpad.

---

## 0. Summary

Mist's *IR* optimizer is already stronger than Mindcode's in the places that need analysis: SSA, SCCP, GVN, range analysis with branch refinement, proven bounds checks, alias-aware load and store elimination, interprocedural summaries, and a storage cost model. Mindcode wins in two other places:

1. **What happens after layout.** Mist does nothing after code generation ("Nothing optimizes after this point", CODEGEN.md). Mindcode runs jump threading, jump straightening, loop rotation, print merging and temporary-variable elimination on the final instruction list.
2. **MLOG v8 instructions.** Mindcode uses `select`, `read` from a string, and `read @counter` dispatch. Mist emits none of them.

There are also two **correctness** findings, which come first:

| # | Finding | Effect |
|---|---------|--------|
| C1 | About 15.5% of the non-integer literals Mist emits are read back **1 ulp off** in game | Constant folding can change results; the interpreter and emulator disagree with the game |
| C2 | The range of `mod` is off by one (`i % 4` gives `[0, 4]`) | Not unsound, but adds a bounds check to the most common indexing idiom |

The biggest wins, ranked by measured effect on real output:

| Rank | Opportunity | Measured on | Saves |
|------|-------------|-------------|-------|
| 1 | Loop rotation (test at the bottom) | p6, 3_reactors, 8_primes | 1 executed instruction per iteration (12–20% of tight loops) |
| 2 | Threading branches through constant block arguments | p2 `match`, 1_formation flag | Whole flag and enum variables disappear |
| 3 | `select` for value `if`s and small arrays (build-gated) | p1 | 13 → 6 lines, 9–11 → 6 executed |
| 4 | An MLOG-level peephole stage (§4.4) | p4, p5, 8_primes | 1–3 instructions per call, print or flag |
| 5 | Drop the redundant `op or x x 0` before 1-D accesses | 8_primes inner loop | 9 → 8 per iteration |
| 6 | `match` → `read @counter` dispatch, or a jump table (build-gated) | p2 | About 3.5 jumps on average → 1 instruction |
| 7 | Declarations unreached by default (now confirmed from source) | every keyed program | −3 lines, −1 executed per run, no draw-buffer pollution |
| 8 | Opt-in budgeted speed mode: inlining, unrolling, return duplication | p4 | About 8 executed per call |

---

## 1. Runtime facts, from the game's source

Sorted by how sure they are.

### 1.1 Settled from source (no in-game test needed)

| Fact | Source | What it changes in Mist |
|------|--------|-------------------------|
| Every instruction costs one slot; only `wait`, `stop` and the world-processor message flush yield | `LogicBlock.updateTile`, `exec.yield` | O2's uniform cost model is exact |
| Running past the last line costs nothing: `runOnce` wraps to 0 and runs line 0 in the same slot | `LExecutor.runOnce` | G8 is right; `end` costs 1 |
| **A name is declared by appearing anywhere as an operand**, executed or not: `LAssembler.var` → `putVar` at assembly | `LAssembler.var` | Settles STORAGE.md §8.3. Make `declare_unreached` the default; the `_decl` guard and the draw at the start go (§4.7) |
| `read`, `write`, `lookup` and `getlink` truncate the index with `(int)num()`; `null` → 0 | `LVar.numi` | Settles the truncation question; `op or x x 0` is redundant for 1-D accesses (§4.5) |
| `equal` tolerance is exactly `abs(a-b) < 0.000001`, for jumps and `op` alike | `ConditionOp`, `LogicOp` | O4's 1e-9/1e-3 safety window can become exact |
| Number literals: `1e3` and `1e-7` parse (exponent path). An integer of 19+ digits overflows `parseLong` → NaN → **a variable name** | `Strings.parseDouble` | Settles CODEGEN.md §9.1 and OPTIMIZE.md §2's caveat (`1e-300`, `-1e19` did parse) |
| Literals are **not** read with correct rounding (C1) | `Strings.parseDouble` | §2.1 |
| A `Building`'s `@x`, `@y` come from immutable fields; a building never moves | `BuildingComp.sense` | Reads of these can be value-numbered across world writes (§4.9) |
| `ucontrol within` writes its result only when the unit is valid | `UnitControlI` | Mist's `set r 0` before `within` is required. Keep it |
| `\n`, `\"`, `\\` and `\uXXXX` escapes in string literals | `LAssembler.unescape` | Any character can be encoded, which jump tables in strings need |

### 1.2 Build-gated (present in 160.7; need a target-build option)

Mist's content table is labelled only `v8`. These must sit behind an explicit target, such as `--target 160`, and must not be assumed:

| Feature | Source | Use |
|---------|--------|-----|
| **Memory blocks store any object, including `null`**: `objectMemory`, upstream PR #12459, 2026-09, build 160 | `MemoryBlock.read/write` | Memory can hold `str`, content, `Unit`, `Building`, `bool` and enum arrays, and a non-number stack. `--memory-keeps-null` becomes implied |
| `select r cmp a b x y` | `SelectI` | §4.3 |
| `read x "str" i` returns the character code; out of range gives NaN → `null` | `ReadI` (CharSequence) | Value-translation tables (§4.6) |
| `read @counter "str" i`: in range it jumps; out of range, `setnum(NaN)` sets `isobj` and **keeps `numval`**, so execution falls through | `ReadI`, `LVar.setnum`, `runOnce` resets `isobj` | One-instruction `match` dispatch (§4.6) |
| `op` kinds `emod`, `ushr`, `round`, `sign`, `logn`, and `format` / `printchar` | `LogicOp`, `FormatI` | Folding and print merging |

### 1.3 Still needing an in-game test

- Whether the logic editor round-trips `\uXXXX` strings and `read @counter` when a player opens and re-saves the processor. G8 had the same concern for jumps past the end.
- The `select` and `read`-string behavior on the exact build players will run, if it differs from 160.

---

## 2. Correctness findings

### 2.1 C1: number literals don't round-trip

Mist writes non-integer numbers as the shortest round-trip decimal, from Python's `repr` (`operands.py:272`). Arc's parser computes `(double)(whole·10^k + dec) / 10^k` from longs and **truncates past 18 fractional digits**, so it is not correctly rounded.

I checked this by running Arc's `parseDouble` and `parseLong` **verbatim in Java 25**, on the plain-decimal literals Mist would emit for 200,005 doubles from five generators. **31,091 (15.5%) read back as a different double**, always by 1 ulp. For example, `0.9452706955539223` is read as `0.9452706955539224`. A Python port (scratchpad `arcparse.py`) agrees with Java on every case.

Causes: 20,419 have a numerator above 2⁵³, so it is rounded before the division; 10,672 have more than 18 fractional digits.

The three literals confirmed in game (`0.30000000000000004`, `0.3333333333333333`, `0.1`) all happen to round-trip, which is why the problem never showed.

**Why it matters.** O4 promises to fold exactly as MLOG computes. When a folded constant doesn't round-trip, the folded program differs from the unfolded one. The difference shows through `strictEqual`, through accumulation, and through any printed result that isn't close to an integer. The reference interpreter and the emulator also read user literals as exact, unlike the game.

**Fix.**

1. Put the ported parser in `mist.codegen`, and make the interpreter and emulator read literals through it.
2. When emitting a constant, try decimal spellings from 1 to 40 significant digits and keep the first that reads back exactly. This rescues 19,545 of the 31,091.
3. If none does, **leave the operation unfolded**. SCCP asks the codegen predicate `representable(x)` before replacing a value.
4. Add a test per failure class, and a property test over random doubles.

### 2.2 C2: `mod` range off by one

`ranges.py` `apply(MOD)` returns `[0, min(a.hi, m)]`. For integer operands, `|a % b| ≤ |b| − 1`. In the probe p7 (`a[i % 4]` for `i in 0..20`), the range comes out as `[0, 4]` and `jump <stop> greaterThanEq k 4` stays in the loop.

Fix: when both ranges are integer, use `m − 1`; otherwise keep `m`. This is sound: the bound is closed and the value is strictly below `m`. That removes 1 executed instruction per iteration and 1 line for every `x % N` index.

### 2.3 Testing gap behind both

The emulator uses the interpreter's arithmetic (CODEGEN.md §9), so neither can catch a disagreement with the game. Two remedies:

- Use Arc's parser in both (above).
- Add a differential run against a game-faithful executor. Mindcode ships a Java port of `LExecutor` (`mindcode/compiler/.../emulator/mimex`), and Java 25 is available.

---

## 3. Architecture: Mist vs Mindcode

| | Mist | Mindcode |
|---|---|---|
| IR | SSA CFG with block parameters | Linear MLOG-like list with an AST context tree |
| Data flow | SCCP, GVN, ranges with widening, LSE with aliasing | One forward data-flow pass on mutable variables |
| Arrays | Abstract `elem`; scalar, memory or keyed storage chosen by cost | `@counter` tables (regular, compact, folded), lookup arrays, `select` |
| After layout | **Nothing** | Jump threading, straightening, single-step elimination, temporary elimination, print merging |
| Size vs speed | O1/V8: never grow; inline only when not larger | `goal = speed`: rank actions by benefit / size, using instruction weights, until 1000 |
| Soundness | Proven ranges, null-aware folding, differential tests | Several opt-in "unsafe" modes |

**What follows from this:**

- Keep Mist's IR. Most of Mindcode's iterated phase (data flow, expressions, conditions, boolean optimization, temporaries) is what SSA plus copy propagation already does, or what range-proven rewrites can do soundly.
- Add **two stages** Mist doesn't have:
  - an **MLOG peephole stage** after layout (§4.4);
  - optionally, a **budgeted speed stage** (§4.8).
- Loop rotation and branch threading belong on the IR, where SCCP and ranges can clean up after them.

---

## 4. Opportunities in detail

Each entry gives the evidence, the effect, the soundness argument, and where it belongs. "Lines" means program size; "executed" means instructions run.

### 4.1 Loop rotation (IR)

**Evidence.** p6 (a `gcd` loop) emits a header `jump body greaterThan a 0`, then the body, then `jump header always`. Each iteration runs the body plus 2. 3_reactors (lines 4, 23), 8_primes (106/122, 131/139, 101/141) and 1_formation (11/27) all do the same.

**Change.** `while c do B` becomes `if c { do B while c }`. Each iteration then runs the body plus 1:

| Loop | Per iteration, before → after |
|------|-------------------------------|
| p6 | 5 → 4 |
| 8_primes counting loop (99 iterations) | 8 → 7 |
| 8_primes sieve inner loop | 9 → 8 (8 → 7 with §4.5) |

**Size.**

- +1 line when the header is just a branch.
- 0 or fewer when the guard folds. A `for` loop over constant bounds with a non-empty range, such as `for i in 0..10`, needs no guard at all.
- More lines when the header computes something (`p * p <= limit`), since that code is duplicated.

**Soundness.** Plain CFG restructuring, preserved by SSA. The guard also gives LICM a real preheader, dominated by the test: Mindcode's hoisting document relies on the same effect.

**O1.** The folded-guard case shrinks the program and is static. The general case costs +1 line for a win in every iteration, so it needs either a relaxation of O1 for loops or the budget of §4.8. **This is a decision for you.**

### 4.2 Threading branches through constant block arguments (IR)

**Evidence.**

- p2: an inlined `if`-chain gives `set _v0 k; jump L`, and `L` is the `match` chain `jump … equal _v0 0 …`.
- 1_formation: the `counting` flag (`set _v0 0; jump 4`, then line 4 is `jump 6 notEqual _v0 1`).

**Change.** For an edge `jump B(c)` with a constant argument, where `B` begins with a branch on that parameter, retarget the edge to the successor that `c` selects. This is LLVM's JumpThreading and needs SCCP evaluated *per edge*. Today `simplify_cfg` only threads empty blocks.

**Effect.**

- p2: all six `set`s go, and each `if`-arm jumps straight to its `print`. The enum value disappears.
- formation: `counting` disappears entirely.

**Size.** Never grows when `B` is only a branch on the parameter. When `B` has other instructions they must be duplicated, so that case is budget-gated.

### 4.3 `select` (build-gated, IR to codegen)

**Evidence.** p1 has two value `if`s on one bool: 13 lines and 9–11 executed. With `select`:

```mlog
sensor _v0 switch1 @enabled
select _v1 notEqual _v0 0 10 20
select _v0 notEqual _v0 0 "on" "off"
print _v1
print _v0
printflush message1
```

That is 6 lines, all executed once. Note also `op notEqual _v0 _v0 0` followed by `jump equal _v0 1`: Mist normalizes the bool, then tests it. The branch can test `notEqual sensed 0` directly; this is Mindcode's "condition streamlining".

**Pattern.** A diamond whose arms are empty or pure and cheap, joining into parameters, becomes one `select` per parameter. Speculation is sound only when the arms have no effects and can't trap (no unchecked `elem`). Do it when `Σ arm cost / 2 + 2 ≥ #params`, the comparison Mindcode makes.

**Also.** Scalarized arrays of 2 to 4 elements on a run-time index: a read takes N−1 `select`s, a write N. This is a new storage option for the cost model; today p3 pays `lookup` + `sensor` + declarations for a 4-element array.

### 4.4 An MLOG peephole stage (new, after layout)

These only appear once names and layout are fixed:

| Rewrite | Evidence | Saves |
|---------|----------|-------|
| Compute the return value into `_r<k>` directly; read `_r<k>` in the caller when it is used before the next call | p4: `op sqrt _v3 …; set _r0 _v3`, then `set _v0 _r0; print _v0` | 2 executed per call |
| Use a volatile built-in directly when the `set` comes right before its only use | p5: `set _v0 @time; print _v0` → `print @time` | 1 |
| Print merging: consecutive constant `print`s, number constants written as MLOG prints them (an integer via `Math.round`) | p5: `print "\n"; print "Time: "`, `print 3; print " items"`; 8_primes: `print "Primes up to "; print 199; print ": "` → 1 | 1 per merged print |
| Jump to a jump (threading), `jump L1 c; jump L2; L1:` → `jump L2 !c`, a jump to the next line, a jump to `set @counter` → the `set` itself | 1_formation lines 31–32 and 35–36 (`jump 4` lands on another jump) | 1 per occurrence |
| `format` merging, `print "A{0}B"; format v` | — | 1 per interpolated value, but see below |

`format` merging is only exact when:

- no printed literal contains `{`; and
- the text buffer can't reach 400 characters within one flush. Near the limit, truncation differs by up to 3 characters.

Mist's text-length warnings already bound the second condition.

### 4.5 Drop `op or x x 0` before 1-D accesses (codegen)

`read`, `write` and `lookup` truncate with `numi()` (§1.1). The bounds checks test the untruncated value and are still exact:

- `i ≤ −1` stops;
- `−1 < i < 0` truncates to 0;
- `N−1 ≤ i < N` truncates to `N−1`.

So the `or` is needed **only before a multiply** when linearizing more than one dimension. This saves 1 executed instruction in 8_primes's sieve inner loop (lines 127 and 136), on every iteration.

### 4.6 `match` dispatch (build-gated)

**Evidence.** p2 has six arms: on average 3.5 compare-jumps run before the arm.

| Form | Instructions to reach the arm |
|------|-------------------------------|
| `read @counter "<\uXXXX line per variant>" m` (fast dispatch) | 1, with out-of-range falling through to the default arm |
| Classic jump table: `op add @counter @counter m` plus a `jump` per variant | 2, and available on every build |
| Value translation, when every arm only yields a constant | 1: `read out "<codes>" m`, plus a `lookup` for content results |

**Soundness.** Enum scrutinees are proven in `0..n−1` by type (I2), so Mist needs no range checks. This is the case Mindcode can only reach through `unsafe-case-optimization`. **Built:** the first and third forms (CODEGEN.md G4, STORAGE.md M8, OPTIMIZE.md O15).

Content scrutinees go through `sensor @id`. As far as Mist's tables go, content IDs are the `lookup` indices it already loads per build.

### 4.7 Declarations unreached by default

Now confirmed from source (§1.1). Put the `draw triangle` lines after the last instruction and delete the `_decl` guard:

- 3 lines and 1 executed instruction saved per run;
- the triangles no longer go into the draw buffer;
- STORAGE.md §8.3 is closed.

### 4.8 Budgeted speed optimizations (opt-in; a decision for you)

Mindcode's central idea: unused instruction space is free. It assigns each instruction a weight (×½ per `if` arm, ×trip count or 25 per loop), then applies the size-growing actions with the best benefit/size ratio until 1000 lines.

Most programs are far below the limit: the examples are 17 to 42 lines. Candidates for Mist:

- **Inlining past the C2 rule.** In p4, `dist` has 3 calls, each with about 8 executed instructions of call overhead (4 parameter copies, return address, jump, result, `set @counter`). `dist(1,2,3,4)` would then fold to one `print`.
- **Unrolling for constant trip counts**, with the count from ranges instead of Mindcode's emulation. Unrolling p3/p7 folds the whole array to constants.
- **Duplicating returns** at call sites, as Mindcode's recursive-function return optimization does.
- **Rotation (§4.1) and threading (§4.2)** in the cases that grow the program.
- **Array initialization**, in both directions:
  - size: 8_primes's 100 `write 0 bank1 k` lines become a 4-line loop (+201 executed once per run);
  - speed: the reverse.

**How it fits V8.** V8's objection is that a silent trade changes speed invisibly, and its "Later" note anticipates this mode. Proposal:

- `--goal size|neutral|speed`, defaulting to today's `neutral`;
- every action applied listed in the report with its size and benefit;
- the weights taken from the existing executed-instruction estimator.

### 4.9 Domain-specific facts as optimizer facts

- **Immutable building properties.** `sensor b @x` / `@y` on a `Building` value become `pure`, not `reads`, so GVN merges them across `ucontrol`. In 6_item_transport, `reach` senses 4 times where 2 would do. This is not valid for `Unit` (they move) or for `@team` (buildings can be captured).
- **Bit-packed `bool` arrays.** Store at most 52 bits per number, which stays exact under the `shl`/`and` round-trip in OPTIMIZE.md §2. Your uncommitted 8_primes edit (`[false; 2500]`) fails today with every storage choice. Packed, it needs 49 numbers and fits one cell. An access costs about 3 more ops (`idiv`, `shr`, `and`), so this is a storage strategy for when nothing else fits, or when it is smaller.
- **Object memory (build ≥ 160).** Opens memory storage to every element type, and to the stack of non-number recursive functions. Today those need the keyed stack.
- **Folding conditions through range-proven arithmetic.** `y + 1 >= 2` → `y >= 1`, Mindcode's condition folding, made sound: do it only when the range of `y` excludes overflow. Mindcode skips that check.

---

## 5. Mindcode techniques not to copy, or to copy only in part

- **`unsafe-case-optimization`, and the guess that a case's input is always an integer.** Mist's types give the same facts with proof.
- **Condition folding and boolean `||` normalization without null or overflow checks.** Mist's typed `bool` makes normalization moot; take only the range-proven form.
- **Unrolling by emulating the loop** to find its trip count. Use ranges and induction variables instead.
- **Backpropagation and temporary-variable elimination as separate passes.** SSA coalescing at name assignment (STORAGE.md M7) subsumes them, apart from the fixed `_r<k>` registers (§4.4).
- **Folded or compact `@counter` tables for large arrays.** Mist's keyed strategy (`lookup`, 3 instructions, no table) dominates there. Tables only pay for tiny arrays, where `select` (§4.3) is better still.

---

## 6. Suggested order

1. **Correctness.** C1 (parser port, representable-only folding, interpreter and emulator use it) and C2. Add the differential test against an `LExecutor` port.
2. **Cheap static wins, never larger:**
   - remove `op or` (§4.5);
   - declarations unreached (§4.7);
   - rotation where the guard folds (§4.1);
   - branch threading without duplication (§4.2);
   - the MLOG peephole stage (§4.4, without `format`).
3. **Target-build option** (`--target`), then `select` (§4.3), `match` dispatch (§4.6) and object memory (§4.9).
4. **Decide the budgeted mode** (§4.8), and rotation and threading that grow the program under it.
5. **Domain facts:** pure building properties, bit-packed bools, range-proven condition folding.

Measure each step with:

- line counts, and the emulator's step count, on `examples/` and the probes;
- the existing executed-instruction estimate, in the report.

### Decisions needed from you

1. Relax O1/V8 for loop rotation (+1 line, −1 per iteration), or only behind `--goal speed`?
2. The target-build option: the default build, and whether `v8` content tables become per-build.
3. Whether C1's fix may *unfold* constants that can't be represented (a few programs get one more `op`), or should instead emit an expression that rebuilds the exact value.
