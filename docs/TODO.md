# TODO

Source of truth: [DOCS.md](DOCS.md). Section references (§) point there.

## 0. Fix & Foundation (MLOG instruction layer)
- [x] Replace runtime-invalid `NewType` checks with runtime-distinguishable operand types or a serializer that does not rely on `isinstance()`.
- [x] Define dedicated operand types matching the IR distinctions in §7.2: values, addresses, memory operands, processor-variable operands, dynamic variable keys.
- [x] Model memory operands correctly: numeric indices for memory blocks, `@this` as a target, and string keys (literal or variable) for dynamically keyed processor variables (§5.5).
- [x] Quote and escape string literals during MLOG serialization.
- [x] Audit instruction serializers and route every operand through the appropriate serializer.
- [x] Include Mindustry content types (`Item`, `Liquid`, `Unit`, `Team`, `Block`, `Building`) in the operand model (§3.2).
- [x] Remove `keyword` from `Op.__slots__`; it is a class-level `ClassVar`.
- [x] Complete module exports.
- [x] Add tests for instruction serialization and invalid operands.

## 1. Instruction Coverage
- [x] Implement Lookup instructions (needed for content-derived keys, §5.5).
- [x] Implement Block Control instructions.
- [x] Implement Unit Control instructions.
- [x] Ensure `draw` (incl. `triangle`/`scale`), `sensor @name`, `read`/`write`, `set @counter`, and `stop` are supported; codegen relies on them (§5.5, §7.3).

## 2. Language Syntax (§2)
- [x] Write a formal grammar for the syntax in §2 ([GRAMMAR.md](GRAMMAR.md)).
- [x] Functions: `func`, parameters, `-> T` return types, implicit final-expression return, explicit `return`, `inline` modifier.
- [x] Bindings: `let`, `let mut`, declarations without initialization (`let x: bool`).
- [x] Visibility: `export`; `public` is an error that names it (SEMANTICS S16).
- [x] Expressions: `if … then { } else { }` as an expression, blocks as expressions.
- [x] Loops: `while … do { }`, `repeat { } until …`, `for … in … do { }`.
- [x] `match` with literal and `_` patterns.
- [x] Types: `number`, `bool`, `str`, Mindustry types, `&T`, `&mut T`, `Array<T, N>`.
- [x] User-defined types: `struct` and `enum` declarations (§3.3).
- [x] Dereference (`*value`) and borrow expressions.
- [x] Array literals: `[a, b, c]` and `[e; N]` (GRAMMAR D15).

## 3. Compiler Frontend (§7.1 steps 1–3)
- [x] Implement lexer/tokenizer.
- [x] Implement parser.
- [x] Define Abstract Syntax Tree (AST).

## 4. Semantic Analysis (§7.1 steps 4–6)
- [x] Specify the static semantics ([SEMANTICS.md](SEMANTICS.md)).
- [x] Symbol table, lexical scopes, and shadowing (§5.1).
- [x] Name resolution (by name; functions as parameters, S32).
- [x] Type checking for primitive, Mindustry, user-defined, reference, and array types (§3).
- [x] Mutability checking (`let` vs `let mut`).
- [x] `match` exhaustiveness checking (§2.6).
- [x] Definite assignment: `let x: T;` assigned before use, immutable bindings assigned once (SEMANTICS S10).
- [x] Ownership analysis: moves and single owner (§4.1).
- [x] Borrow checking: shared `&T` vs exclusive `&mut T` (§4.2–4.3).
- [x] Report an error for `inline` on a recursive function (§7.3).

## 5. Intermediate Representation (§7.2)
- [x] Define an IR independent of MLOG instruction sequences.
- [x] Distinguish values, addresses, memory operands, processor-variable operands, dynamic keys, control flow, and Mindustry operations (after storage selection: `slot`, `address`, `key`, `check`; STORAGE.md M3).
- [x] Represent optimization metadata (numeric ranges).
- [x] Model a dynamically keyed element access as one logical operation, so the key is not separated from its index (§5.5 "Important indexing detail").
- [x] Lower AST to IR.

## 6. Optimization (§8)
- [x] Constant folding and propagation.
- [x] Dead-code elimination.
- [x] Common subexpression elimination.
- [x] Copy propagation.
- [x] Control-flow / jump simplification.
- [x] A branch on one shifted bit tests a mask: `(w shr k) and 1 == true` as `(w and 2^k) != 0` (OPTIMIZE.md O9).
- [x] Loop optimization and strength reduction.
- [x] Loop-invariant motion of `slot`, `address` and `key`, and of loads through them, so a strip-mined packed loop reads each word once per chunk (OPTIMIZE.md O7, STORAGE.md §5.6).
- [x] Load/store elimination, using borrow/aliasing information (§4.4), with dead stores found across blocks (OPTIMIZE.md O5).
- [x] Dynamic-key reuse.
- [x] Numeric range analysis.
- [x] Operations on one small integer, and `match`es that only choose constants, as one `read` of a constant string (OPTIMIZE.md O15).
- [x] Constant chains of `|`, `&` and `^` within `[-2⁵³, 2⁵³)`, in the IR and, on packed words, on the MLOG lines (OPTIMIZE.md O14, CODEGEN.md G10).
- [x] `floor(x / d)` as one `idiv` when the quotient is surely finite (OPTIMIZE.md O16).
- [x] `and` and `or` of two `bool` values as one `land` or `lor` where the result is stored, not tested (OPTIMIZE.md O18).

## 7. Storage Model (§5, §8.3)
Spec: [STORAGE.md](STORAGE.md). Its §8 lists the MLOG behaviors still to confirm in game.
- [x] Map source bindings to generated MLOG names; never emit source names as-is (§5.1).
- [x] Reuse processor variables where safe (register-like allocation): within a function, and across functions that can't be active together (STORAGE.md M7).
- [x] Array move elimination, so copies don't distort the cost model (STORAGE.md M1).
- [x] Arrays across calls: shared layouts, or copy-in/copy-out (STORAGE.md M2).
- [x] Arrays: scalarized processor variables strategy.
- [x] Arrays: Memory Cell / Memory Bank strategy (any value on build 160; 64 / 512 capacity).
- [x] Arrays: dynamically keyed processor variables strategy (§5.5):
  - [x] Declare every possible key via `draw` operands (up to 6 per `draw triangle`), emitted by code generation (CODEGEN.md §8).
  - [x] Derive keys with `lookup` + `sensor @name`.
  - [x] Load per-category index-to-name tables from the target game version, not hard-coded. `content/v8.txt`, read in game, is the default: items, liquids, units and blocks (STORAGE.md §8.1). Its build number is still to be named.
  - [x] Share a category between arrays, one after another: `index = b + i`, base 0 for the one used most (STORAGE.md §5.3).
  - [x] Account for `draw` side effects on the draw buffer / `drawflush`. The declarations run on the first run only, when every corner is `null` (MINDUSTRY.md §6).
  - [x] Leave out the triangles for names other lines already name, and declare in operands lines leave unused (`jump … always`, unary `op`, `draw`) (CODEGEN.md G16).
  - [x] Count the lines the MLOG rewrites made among those that open every run, so stores computed there declare their names too (CODEGEN.md G16).
  - [x] Put the declarations after the program by default, settled by the game's source (`LAssembler.var`); keep a first-run block only for what must run once, constant keyed stores counting when there are two or more; `--declare-first` for the old layout (CODEGEN.md G7, STORAGE.md §8.3).
- [x] Cost model to choose a strategy per array (index range, element type, access pattern, init cost, read/write cost, capacity, total instructions).
- [x] Arrays that never change as constant strings, read and bounds-checked in two instructions (STORAGE.md M8).
- [x] Small arrays updated through a jump table (STORAGE.md M9).
- [x] Jump tables that check the bounds too, at single accesses to larger arrays (STORAGE.md M10).
- [x] Bounds checks proven one side at a time (OPTIMIZE.md O20), and left out in `unsafe` blocks, or everywhere with `--unsafe` (SEMANTICS.md S20).
- [x] Strip-mine loops over spanned and packed arrays, entered by any number of edges (STORAGE.md §5.6).
- [x] Keyed elements at a constant index as the variable itself (STORAGE.md §5.3).
- [x] Keyed accesses whose key the MLOG rewrites find constant (`lookup`, `sensor @name`, `read`/`write @this`) folded to the variable itself (CODEGEN.md G10).
- [x] Packed words set whole when an initialization and the constant stores after it set every bit, even through element references GVN shared (STORAGE.md §5.5).
- [x] Confirm constant strings and `read @counter` in game, and that they survive the logic editor (STORAGE.md §8.8).
- [x] Struct representation as one variable per field (IR.md I3, I4).
- [x] Arrays local to recursive functions, saved whole on the stack around re-entering calls (CALLS.md §6).

## 8. Call Lowering (§7.3)
Spec: [CALLS.md](CALLS.md).
- [x] Build the call graph and detect cycles (incl. mutual recursion).
- [x] Inline `inline` functions; handle `return` inside inlined bodies.
- [x] Auto-inline when `k·B ≤ B + 1 + k·(p + 2)`.
- [x] Call by address with static frames (params, locals, result, return address) and `set @counter` returns (CODEGEN.md §4.1).
- [x] Tail calls: forward the caller's return address (CODEGEN.md §4.1).
- [x] Copy-in / copy-out for `&T` / `&mut T` parameters; reuse the computed key for dynamically keyed elements (IR.md I6, STORAGE.md M2).
- [x] Stack strategy for recursive functions: push/pop only live values; recursive tail calls become loops.
- [x] Don't save parameters that every call in the cycle passes on unchanged (CALLS.md C9).
- [x] Stack storage: memory block via `--stack <block>`, else dynamically keyed variables.
- [x] Error naming the recursive functions when a stack is needed but no storage is available.
- [x] Overflow check with `stop` unless depth is provably bounded (CALLS.md §6: a decreasing parameter guarded from below).

## 9. Code Generation & Validation (§7.1 steps 10–12, §7.4)
Spec: [CODEGEN.md](CODEGEN.md).
- [x] Resource and instruction-cost analysis. The report gives lines and an estimate of instructions executed per function, inlining, memory blocks, content categories and the stack (CODEGEN.md G6).
- [x] IR-to-MLOG code generation.
- [x] Temporary variable allocation.
- [x] Label generation and resolution to line numbers.
- [x] Enforce the 1,000-instruction limit; on failure report the largest functions and their inline counts.
- [x] Respect target limits from §6 (text/draw buffers, message block, unit binding). Warnings for draw loops without `drawflush` and for long constant text; unit binding by W5 (MINDUSTRY.md §6).
- [x] Final validation and MLOG serialization.
- [x] The `mist` command: `mist file.mist [-o out.mlog] [--memory cell1 …] [--stack bank1]`.
- [x] Tail duplication chosen by a beam search, 4 states wide (at least 3), in place of the fixed greedy order (CODEGEN.md G10).
- [x] A join's one reader of a block parameter copied into each predecessor, so the edge copies go; hoisting one arm's copy above the branch runs no fewer lines and is not done (CODEGEN.md G10).
- [x] Invariant call-frame setup (arguments, return addresses) hoisted out of loops into a preheader, on the MLOG lines, where the IR's loop-invariant code motion can't see it (CODEGEN.md G14).
- [x] Independent work on threads: speed levels past the first, the two loop layouts, the beam's successors (DECISIONS.md V8).
- [x] A frequency estimate that knows branches and constant trip counts, for tail duplication's beam search, the loop layout and the report (CODEGEN.md G11).
- [x] Line weights that conserve flow through branches, rotated loop tests, jumps past settled branches and tail duplication, checked as invariants (CODEGEN.md G11).
- [x] Calls that return past a `jump … always` at their return address, and parameters not set again to a value they still hold after a call that doesn't write them (CODEGEN.md G10).
- [x] A branch over a `jump … always` turned around only once tail duplication is done, so the jump may still take a copy that folds (CODEGEN.md G10).
- [x] Divisions of two constants folded on the MLOG lines when the quotient is an integer (CODEGEN.md G10).
- [ ] A frequency estimate on the MLOG lines themselves: branch probabilities carried through the line rewrites (constant jumps, jump threading, unreachable and dead lines), so they keep the flow too, and a copy's fall-through known exactly. A first try chose slower programs and was too slow for the beam search (CODEGEN.md G11).
- [x] Branch chances and loop laps from what values are likely to be, measured by `mist-bench estimate` (CODEGEN.md G11).
- [x] Loops whose inputs are all constants run while compiling (OPTIMIZE.md O24).
- [ ] Constant loops that fill or read arrays, run while compiling (OPTIMIZE.md O24).
- [ ] The first laps of a loop peeled while its values are constant, as in `for r in 0..@links` over work that only depends on `r`: tail duplication does it only by luck (OPTIMIZE.md O21, CODEGEN.md G10).
- [x] One test for several laps of a counted loop, and bodies repeated until their values come back (OPTIMIZE.md O21).
- [x] Branches, comparisons and operations settled by ranges and remainders (OPTIMIZE.md O22).
- [x] Values computed only on the paths that use them (OPTIMIZE.md O23).
- [x] `select` for jumps that only choose what variables hold (CODEGEN.md G17).
- [x] One `read @counter` for `match`es and `if` chains on enums, content, bands of `<`, negative cases and values with no proven range (CODEGEN.md G4).
- [x] Helper processors: functions run on helper processors, started early and waited for late, checked by emulating the processors together (CALLS.md C7).
- [x] `#[parallel(micro, logic, hyper)]` gives the processors; functions move where an estimate of ticks says running at the same time pays, and further only to fit; a stopping helper stops the program; the emulator runs each processor at its kind's speed (GRAMMAR.md D17, CALLS.md C8).
- [x] An example on four processors: `examples/10_helper_processors.mist`, checked against the reference interpreter (GRAMMAR.md D17).
- [ ] Placement that splits one function's calls between helpers (a copy on each), and that runs a loop's iterations on several helpers.

## 10. Standard Library / Mindustry Integration (§10)
- [x] APIs for unit control, building control, item/liquid handling, radar/locate, displays, sensors, processor communication (MINDUSTRY.md).
- [x] Typed processor communication: exposed variables (`expose name: T;`) and remote processors (`remote w = processor2 { x: T }`) (MINDUSTRY.md W6, W7).
- [x] Confirm in game that `read`/`write` reach another processor's variables by name for every shared type (MINDUSTRY.md §5.2).
- [x] Domain types that prevent invalid value/operation combinations: methods only on `Building` and `Unit`, constant properties and radar filters, `sensor` typed by its property.

## 11. Testing
- [x] Lexer and parser tests.
- [x] Semantic analysis tests (types, ownership, borrowing, exhaustiveness).
- [x] IR and optimization tests.
- [x] Storage-strategy tests.
- [x] Call-lowering tests (inline, by address, tail calls, stack).
- [x] Code generation tests.
- [x] Validate generated MLOG programs (in game or with a simulator). With the emulator (CODEGEN.md §9); the in-game behaviors it assumes are listed in STORAGE.md §8, CODEGEN.md §9.1 and MINDUSTRY.md §5.2.

## 12. Editor Support (§7.5)
- [x] Language server, `mist lsp`: diagnostics, hover, definition, references, rename, outline, completion, signature help, inlay hints, semantic tokens, completing a line on Enter (LSP.md L1–L10).
- [ ] Errors that only compiling finds (the 1,000-line limit), and an editor extension.

## Open Design Decisions (§11)
- [x] String ownership and representation. v1: DECISIONS.md V1.
- [x] Generics and trait system. v1: DECISIONS.md V2.
- [x] Dynamic collection (`Vec`) allocation strategy: a fixed capacity, DECISIONS.md V3.
- [x] Module and package system. v1: DECISIONS.md V4.
- [x] Fixed-size array representation. v1: DECISIONS.md V5.
- [x] Dynamically keyed array capacity and key domains. v1: DECISIONS.md V6.
- [x] Formal verification scope (Lean, §9.1). v1: DECISIONS.md V7.
- [x] Optimization behavior under the 1,000-instruction limit. v1: DECISIONS.md V8.
