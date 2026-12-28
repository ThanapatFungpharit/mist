# Connection Map Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `mist` shows what to link to the main processor of a program with helpers.

**Architecture:** The driver knows which functions each helper runs and the planned program knows its links and memory, so the driver makes a `Connections` and puts it in the `Output`. The command prints it, giving it the file names.

**Tech Stack:** Rust, no new dependency.

**Spec:** `docs/superpowers/specs/2026-12-28-connection-map-design.md`

## Global Constraints

- The MLOG, in files and on standard output, doesn't change: no golden file may.
- The map goes to standard error, after warnings and the report.
- No commits: the units-on-helpers work below it isn't committed.

## Review Focus

- `remote w = processor500`: one row for the 499 numbers before it, not 499.
- Declared numbers with gaps (`processor3` alone): the gap is shown as links to make.
- No helper used: the map says so, and lists every helper as not needed.
- Memory that `--memory` offers and the program doesn't use isn't listed.
- `message10` comes after `message2`.

### Task 1: `Connections` in the compiler

**Files:** create `crates/mist/src/codegen/connections.rs`; modify `codegen/mod.rs`, `codegen/report.rs` (`Output.connections: Option<Connections>`), `driver.rs`; test in `crates/mist/tests/suite/remote.rs`.

**Produces:**
- `Connections::new(program: &Program, allocation: &Allocation, runs: &[(usize, Vec<Name>)]) -> Connections`, `runs` by index into `allocation.helpers`
- `Connections::shown(&self, file: impl Fn(Option<&str>) -> Option<String>) -> String`, `None` being the main processor; ends with a newline

- [ ] Tests that assert the whole map for: helpers used beside links; an idle helper below one used; gaps; no helper used; memory and the stack. And that a program without helpers has none.
- [ ] See them fail, implement, see them pass.

### Task 2: the command and the documents

**Files:** `crates/mist-cli/src/main.rs`, `crates/mist-cli/tests/cli.rs`, `docs/CALLS.md` C8 and its table row, `docs/guide/several-processors.md`, `CHANGELOG.md`.

- [ ] Tests: with `-o` the map names each file; without it, no file, and standard output is as before.
- [ ] See them fail, implement, see them pass. Update the documents.
- [ ] All tests, clippy, `cargo fmt --check`, golden files unchanged.
