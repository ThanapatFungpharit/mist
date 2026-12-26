# Conveniences Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The small things that programs now write out by hand: comparing, updating and swapping values, loops that give a value, named arguments, functions inside functions, names for types, ranges as values, slices.

**Architecture:** Most of it is checked where it is written and lowered to IR that exists, so no pass after `ir::lower` changes. `loop` and `type` are words only where they can't be names.

**Tech Stack:** Rust 2024, no new dependencies.

**Spec:** `docs/superpowers/specs/2026-12-26-language-gaps-design.md`, step 3

## Global Constraints

- Programs that compile now still compile, and run no more instructions: `loop` and `type` stay usable as names.
- Every error is reported, and none cascades (S15). The output is the same on every run.
- Each task updates the specs with their summary tables, the guide, the changelog, the language server and both editor grammars.

## Review Focus

- `P { x: f(), ..p }` where `f` changes `p`: fields and base are read in the order written.
- `(a[i], a[j]) = (a[j], a[i])` with `i == j`, and `(i, a[i]) = (1, 5)`: values first, then places from left to right.
- `==` on an enum with values never reads the values of another variant.
- `break value` in a `while`, whose condition may end it without a value, is an error.
- Named arguments run in the order written, not that of the parameters.

---

### Task 1: structs

**Files:** `syntax/{ast,parser,printer,walk}.rs`, `semantics/{checker/expressions,evaluate,flow}.rs`, `ir/lower/expressions.rs`, `tests/suite/conveniences.rs` (new).

- [x] `==` and `!=` on structs, tuples, arrays and enums with values whose parts can all be compared (S5 extended). An enum compares its variant, then the values of that variant. It borrows both sides.
- [x] `struct P { x: number = 0 }`: a constant or `null`, as for parameters (S27); a literal may leave the field out.
- [x] `P { x: 1, ..p }`: the other fields from `p`, which is moved if one of those moves.
- [x] All three in constants too.

### Task 2: assignment to several places, and loops

- [x] `(a, b) = (b, a)`: places or `_`, nested; values first. `=` only.
- [x] `loop { … }`, and `break value;` / `break name value;` out of it. Its type joins those of its `break`s (S15 order), and is `!` without one. A `break` with a value out of another loop is an error.

### Task 3: named arguments

- [x] `aim(x, fire: true)`: after those by position; each parameter once; those left out need a default, wherever they stand. For the program's functions and methods, not for built-ins, variants or values that are functions.

### Task 4: functions in functions

- [x] `func` inside a block is seen in the whole block, uses no variables around it, and has a name of its own for messages (`outer::inner`). It may be generic if the outer one isn't.

### Task 5: names for types

- [x] `type Grid = Array<number, 9>;`, `type Pair<T> = (T, T);`, exported and imported like structs. A cycle is one error. Errors show the type it stands for.

### Task 6: ranges and slices

- [x] `let r = 0..n;` has the type `Range`, a struct of the library with `start` and `end`; `for i in r`, `r.contains(x)`. `for i in 0..n` lowers as it does now.
- [x] `a[2..5]` copies elements of an array between constant ends into an `Array<T, 3>`; ends out of range are errors (S20).
