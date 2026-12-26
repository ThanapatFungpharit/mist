# Faster Game Programs Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Programs that control units and buildings run fewer instructions.

**Architecture:** One new IR pass for repeated readings, one new rule in `opt::simplify`, a wider null rule in `opt::peephole`, and a data flow in code generation for the bound unit. Each is general; none knows a benchmark.

**Tech Stack:** Rust 2024 (the workspace).

**Spec:** `docs/superpowers/specs/2026-12-26-faster-game-programs-design.md`

## Global Constraints

- No program of `bench`, the examples, the guide or `research/mindcode-bench` may run more steps than before.
- Facts: `@x`, `@y`, `@type`, `@size`, `@maxHealth`, `@liquidCapacity`, `@powerCapacity`, of a `Building`. Not `@itemCapacity`.
- A semantics test asserts literal output or MLOG, since the interpreter and the emulator share lowering.
- The documents and the changelog change with the behavior. Citations stay accurate.
- Nothing is committed until the user asks: the tree holds the unfinished `processors` work.

## Review Focus

1. A building's position read before and after `wait`, in a loop, or around a call: read again (Task 1).
2. A position read, `u.take_building()` or `u.drop_payload()`, then read: read again (Task 1).
3. A sensed value that is `null`, in a dropped test: `null` reads as 0 in both tests, so it goes the same way (Task 2).
4. `x == 1` before `x >= 1`: `equal` allows a tolerance, so 0.9999999 passes the first only; both tests stay (Task 2).
5. A second `ubind`, `release`, or a call that binds, on one way into a block: the unit is still copied (Task 4).

---

### Task 1: Readings that hold

**Files:** Create `crates/mist/src/opt/readings.rs`; modify `opt/mod.rs`, `semantics/catalog.rs`; test `tests/suite/world.rs`; docs OPTIMIZE.md (new O25), MINDUSTRY.md §3.

**Interfaces, produced:** `pub fn readings(f: &mut Function, _: &Context) -> bool`, after `gvn` in `PASSES`; `catalog::FIXED: [&str; 7]`; `Operation::moves_buildings(&self) -> bool`.

A forward data flow of (building, property) to the value read. A block that a later block jumps to starts with nothing; another starts with what all its predecessors end with, the same value on each. A call, `wait`, `show_message`, the wait for a helper, `take_building`, `take_unit` and `drop_payload` forget everything.

- [x] Tests in `world.rs`: counts of `sensor … @x` lines for a straight repeat (1), across an `if` (1), `@health` and `@itemCapacity` (2), and each case of Review Focus 1 and 2 (2). Run: fail.
- [x] The pass. Run: pass.

### Task 2: Tests that can't matter

**Files:** Modify `opt/simplify.rs`, `analysis/conditions.rs`; test `tests/suite/opt.rs`, `conditions.rs` unit tests; docs OPTIMIZE.md O9.

**Interfaces, produced:** `Test::settles(self, holds: bool, other: Test) -> Option<bool>`: what `self` holding, or not, says of `other`; ordered comparisons of the same two operands, or of one value with two number constants.

A branch on `T` with an edge to `S` and one to an empty block that branches on `T2` is a jump to that block, when `T` going to `S` settles `T2` for an edge equal to its own.

- [x] Unit test of `settles` against evaluating both comparisons on numbers around the constants and `null`. Run: fail, then implement.
- [x] Tests in `opt.rs`: `if x < 0.25 { 2 } else if x < 0.75 { 1 } else { 0 }` tested with `!= 0` makes one test; Review Focus 3 prints the same; 4 keeps both. Run: fail, then implement.

### Task 3: `+ 0` read as a number

**Files:** Modify `opt/peephole.rs`, `semantics/catalog.rs`, `crates/mist-vm/src/world.rs`; test `opt.rs`; docs O4.

**Interfaces, produced:** `Operation::reads_numbers(&self) -> bool`, for `Unit.move`, `approach`, `pathfind`, `within`, `aim`, `mine`, `Building.aim` and `spawn_unit`.

The world model logs `null` as 0 for those operands, as the game reads it.

- [x] Tests: `u.move(b.sensor(@x) + 0, 1)` has no `op add`; `print` of the same keeps it. Run: fail, implement, pass.

### Task 4: The bound unit across joins and loops

**Files:** Create `codegen/bound.rs`; modify `codegen/emit/{mod,blocks,instructions}.rs`; test `world.rs`; docs MINDUSTRY.md §5.4.

**Interfaces, produced:** the unit bound at the start of each block, the greatest fixed point over all predecessors.

- [x] Tests: a unit sensed after an `if` and in a `for` inside its block has no `set _v @unit`; Review Focus 5 keeps right. Run: fail, implement, pass.

### Task 5: Benchmarks, documents, verification

- [x] `bench/haul.mist`, `bench/waves.mist`, `bench/damage.mist`: the three programs of the spec's table, ended.
- [x] Changelog, OPTIMIZE.md §9, and the golden files written again and reviewed.
- [x] Every program measured against the build before; every test, clippy and fmt.
