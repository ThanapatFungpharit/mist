# Recursion, Stack and Compile-Time Evaluation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Recursive programs run fewer instructions, and what follows from constants runs while compiling.

**Architecture:** One evaluator of IR regions in `opt::evaluate` takes the place of the one for loops. `calls::linear` turns one-call recursion into two loops before inlining. `calls::undo` chooses parameters to undo, and `calls::frame` gives saved values slots; code generation follows the stack pointer.

**Tech Stack:** Rust 2024 (the workspace).

**Spec:** `docs/superpowers/specs/2026-12-27-recursion-stack-constants-design.md`

## Global Constraints

- No program of `bench`, the examples or `research/mindcode-bench` runs more instructions than the baseline.
- Results are those of MLOG's own arithmetic (`analysis::fold`), in the same order.
- Limits: 1,000,000 instructions for a call, 100,000 for a loop, 64 stores left.
- Every semantics test asserts literal printed output.
- Documents, their summary tables and the changelog change with the behavior.
- One commit for each task, on `feat/recursion-stack-constants`.

## Review Focus

1. Recursion that never ends, on constants: it still compiles, quickly, and the call stays (Task 1).
2. A constant index out of range inside a call: the program still stops there, after what it printed before (Task 1).
3. `f(0.1)` with `f(n - 1)`: `0.1 - 1 + 1` isn't `0.1`, so `n` is saved (Task 2).
4. A saved value used after the second of two calls on one path, and before it on another (Task 3).
5. A recursive function that calls another recursive function while it has values in its frame (Task 3).

---

### Task 1: Regions on constants

**Files:** Rewrite `crates/mist/src/opt/evaluate.rs`; modify `opt/mod.rs`, `opt/sccp.rs` (drop `run_loop`); test `tests/suite/opt.rs`; docs OPTIMIZE.md O24, TODO.md.

**Interfaces, produced:** `pub fn run_constants(program: &mut Program, n: usize, steps: usize) -> bool`, called by `optimize_nth` (100,000) and `optimize` (1,000,000).

- [x] Tests: `fib(15)`, mutual recursion, a sieve of 1,000, a sort of a constant array by a recursive function, and a table of 300 elements read at a run-time index: printed output, and no `call` or loop left. Review Focus 1 and 2. Run: fail.
- [x] The evaluator. Run: pass.
- [x] Tests of run-time recursion that now fold get an argument the compiler can't know.
- [x] All tests, clippy, fmt, `bench --compare`; golden files; docs; commit `feat(opt): …`.

### Task 2: Undoing, and two loops

**Files:** Create `calls/undo.rs`, `calls/linear.rs`; modify `calls/{mod,plan}.rs`, `ir/nodes.rs`, `ir/printer.rs`, `codegen/emit/{mod,blocks,calls}.rs`, `mist-vm/src/interpreter.rs`; test `tests/suite/recursion.rs`; docs CALLS.md C10, C11.

**Interfaces, produced:** `Saved::undone: Vec<(ValueId, i64)>`: after the call the variable holds the value plus that number. `linear::two_loops(program: &mut Program) -> bool`, before inlining.

- [x] Tests, each on a run-time value, with a memory and a keyed stack: `fib`, factorial, `n + sum(n - 1)`, a recursion that prints before and after its call, merge sort. Review Focus 3. Factorial has no `_sp`. Run: fail.
- [x] `undo`, then `linear`. Run: pass.
- [x] Checks, docs and commit, as in Task 1: `feat(calls): …`.

### Task 3: Frames

**Files:** Create `calls/frame.rs`; modify `calls/{plan,bound}.rs`, `ir/nodes.rs`, `codegen/emit/calls.rs`, `mist-vm/src/interpreter.rs`; test `tests/suite/recursion.rs`; docs CALLS.md C5, C6, C12, CODEGEN.md §4.1, §5, DOCS.md §7.3.

**Interfaces, produced:** `Saved::moves: Vec<usize>`: the slots that a `save` writes or a `restore` reads, slot 0 for the return address. `Saved::slots` is what the activation holds at the call.

- [x] Tests: Review Focus 4 and 5; a value used only after both calls is written once and read once; a full stack still stops. Run: fail.
- [x] Slots and data flow, the emitter's pointer, the interpreter. Run: pass.
- [x] Checks, docs and commit, as in Task 1: `feat(calls,codegen): …`.
