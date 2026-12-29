# Units on Helper Processors Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A program that is too large because of its unit code fits on several processors.

**Architecture:** `calls::remote` learns which functions act on the unit they are given, and gives their calls two protocol steps of their own, which the schedule moves nothing past. The driver places such functions only when the calculating ones aren't enough.

**Tech Stack:** Rust 2024 (the workspace).

**Spec:** `docs/superpowers/specs/2026-12-27-units-on-helpers-design.md`

## Global Constraints

- Programs that compile today give the same MLOG: no golden file changes.
- Actions happen in the order they have on one processor.
- Only scalars cross. `wait`, printing, drawing, linked blocks, memory, `@unit`, `@links`, `rand` and `ubind` keep a function in place.
- CALLS.md C7 and C8, their summary table, the guide page and the changelog change with the behavior.

## Review Focus

1. A function that gets two units and commands one: the helper binds that one (Task 1).
2. A command before and after the call: neither passes it (Task 1).
3. A function that commands its unit only through another function (Task 1).
4. A helper too small for the largest function: that one goes back, and the program still compiles (Task 2).
5. A function that commands a unit and may stop: the program stops too (Task 1).

### Task 1: Calls that act on a unit

**Files:** `crates/mist/src/calls/{remote,schedule,placement}.rs`, `crates/mist/src/codegen/emit/instructions.rs`, `crates/mist-vm/src/emulator.rs`; tests in `crates/mist/tests/suite/{calls,remote}.rs`.

**Interfaces, produced:**
- `pub fn acting(program: &Program) -> Vec<Name>`: functions that can move but aren't in `offloadable`, largest first.
- `pub const RUN: &str = "remote.run"` (processor, number) and `pub const JOIN: &str = "remote.join"` (processor, stops): `mistcall` written and waited for, as barriers to the schedule.
- `run_linked` adds each helper's log to the main processor's, tick by tick.

- [ ] Write failing tests. `acting` gives exactly the functions that the constraints allow. A program with a command before, in and after a moved function logs the literal `ucontrol` lines in order. So do a second unit argument, a nested call and a function that stops.
- [ ] Run `cargo test -p mist --test suite remote:: calls::`: the new tests fail.
- [ ] Implement. The unit is the parameter that the function's commands receive, itself or through calls; a function without exactly one such parameter stays. `helper` puts `ubind` of it before the call.
- [ ] Run the same tests: all pass.

### Task 2: Placing them

**Files:** `crates/mist/src/driver.rs`; tests in `crates/mist/tests/suite/remote.rs`.

**Interfaces, consumed:** `acting`.

- [ ] Write failing tests. A program over 1,000 lines of unit code compiles with `processors { hyper: 2 }`, each file within the limit, and logs what the reference interpreter logs. One whose largest function doesn't fit a helper compiles too.
- [ ] Implement. After `offloadable` runs out, the largest of `acting` moves. A helper that doesn't fit, with no other helper to try, gives its largest acting function back for good. While acting functions are placed, a program too large at `SMALLEST` without tables isn't compiled at other levels, unless nothing is left to move.
- [ ] Compile `~/Documents/mist/attack.mist --memory bank1 bank2` with 2 and with 3 hyper processors. Report lines and time, whether it fits or not.

### Task 3: Documents and checks

- [ ] CALLS.md C7, C8 and the table; `docs/guide/several-processors.md`; CHANGELOG.
- [ ] `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`: all pass.
- [ ] `mist-bench bench --compare` against the baseline: no program runs more instructions.
