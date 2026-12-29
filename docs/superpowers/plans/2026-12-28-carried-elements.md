# Carried Elements Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An element found or read on one lap is reused on the next, and across branches.

**Architecture:** A new pass, `opt::carry`, runs once after storage selection. It names each element by an interned expression of its index, looks for the expression at the end of each way into a block, translating block parameters along the edge, and passes what it finds as a new parameter. Where the block is a loop's body, the loop's test is first copied to each way back.

**Tech Stack:** Rust (edition 2024), no new dependency.

**Spec:** `docs/superpowers/specs/2026-12-28-carried-elements-design.md`

## Global Constraints

- No path runs more instructions; bounds checks don't move, and no read moves ahead of one.
- No program of `bench` and `examples` runs more instructions than on `6e9af98`.
- Iterate `f.order`, `dom.rpo` or sorted ids, never a hash table. No `unsafe`.
- Each task ends with `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check` passing.
- Commits cite O26: `perf(opt): … (OPTIMIZE.md O26)`.

## Review Focus

- A `store` through another index between the read and its reuse: the element is read again (Task 2).
- An index out of range on a later lap: the program stops with the same text printed (Task 2).
- An index that isn't whole, `a[0.5]` then `a[1.5]`: no two are taken for one (Task 2).
- A loop that runs zero times or ends by `break`: values used after it are right (Task 1).
- A call that writes the array in the loop: nothing is carried past it (Task 2).

### Task 1: Copy a loop's test to its ways back

**Files:** create `crates/mist/src/opt/rotate.rs`; modify `crates/mist/src/opt/mod.rs`; unit tests in `rotate.rs`.

**Interfaces:** produces `pub(super) fn rotate(f: &mut Function, dom: &Dominators, l: &Loop) -> Option<BlockId>`: the loop's new header, its body's first block. `None`, with `f` unchanged, unless the header ends in a branch of which one side stays in the loop, that side's block has no other way in, and the header only has pure instructions, at most 4.

- [ ] Test `a_rotated_loop_keeps_its_results`: on loops with zero laps, `break`, `continue`, nesting, and values used after the loop, the verifier accepts the function and the interpreter prints the same.
- [ ] Implement: a copy of the header for each back edge, then new block parameters where its values meet.
- [ ] Checks pass; commit.

### Task 2: Carry names and values

**Files:** create `crates/mist/src/opt/carry.rs`; modify `crates/mist/src/opt/mod.rs`, `crates/mist/src/driver.rs`; tests in `crates/mist/tests/suite/carry.rs`, registered in `main.rs`.

**Interfaces:** consumes `rotate`. Produces `pub fn carry(program: &mut Program) -> bool`: whether anything changed; called in `driver` between `select_storage` and `plan_calls`.

- [ ] Tests, with literal printed output: `two_indices_read_one_element_a_lap` (two-sum; fewer steps than 43,050 with `@links` 36), `swapped_neighbours_carry_one` (bubble sort), and one for each line of Review Focus.
- [ ] Implement by the rules of the spec. Accept a name (2 instructions) or a value (1 more, or 3 where only reads use the name) only where it saves more than the parameters it adds on the longest way.
- [ ] Measure always keeping the carried program against letting the estimate choose, on the 142 programs, and keep the better.
- [ ] Checks pass; commit.

### Task 3: Docs, golden files and results

**Files:** modify `docs/OPTIMIZE.md` (O26 in §4 and the table), `CLAUDE.md` if the list of passes changes, `CHANGELOG.md`, `crates/mist/tests/golden`, `research/mindcode-bench/RESULTS.md` (a paragraph).

- [ ] `MIST_GOLDEN=update cargo test -p mist --test suite golden`, then `bench --compare` shows no program with more instructions.
- [ ] Compare the 142 programs with the profile of `6e9af98`; list every one that runs more.
- [ ] Checks pass; commit.
