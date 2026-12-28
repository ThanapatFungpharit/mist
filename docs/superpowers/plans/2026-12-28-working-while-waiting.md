# Working While Waiting Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The main processor does other work, across loops and branches, while its helpers run.

**Architecture:** A new pass, `calls::delay`, moves each wait to a later block before the existing list schedule orders the block. Placement's estimate runs the same pass and carries each helper's remaining work to the block of the wait. A second pass, `calls::extract`, turns loops that only calculate into functions, so placement and the schedule treat them as they treat any function; those that stay are inlined back.

**Tech Stack:** Rust (edition 2024), no new dependency.

**Spec:** `docs/superpowers/specs/2026-12-28-working-while-waiting-design.md`

## Global Constraints

- **Before Task 1:** the uncommitted units-on-helpers and connection-map work is committed by the user, or with their yes. Then branch `feat/working-while-waiting` from it, and save the reference: `cargo run --release -p mist-bench -- bench --json <scratchpad>/before.json`.
- A program that uses no helper gives the same MLOG as before: golden files of programs without `processors` don't change.
- No program takes more ticks or instructions than in `before.json`.
- The order never depends on a hash table: iterate `f.order`, `dom.rpo` or sorted ids. No `unsafe`.
- Every task ends with these passing: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`.
- Commits: conventional, with a scope, citing decisions: `perf(calls): … (CALLS.md C13)`.

## Review Focus

- An early `return` between the call and the use: the wait stays, so the next pass never starts a busy helper (Task 2).
- A call in a loop whose result is used after the lap's inner loop: the wait stays within the lap (Task 2).
- A result used inside a later loop: the wait stays before that loop, and doesn't run in every lap (Task 2).
- A result used on one side of an `if` only: the wait comes before the `if` (Task 2).
- A loop that the compiler can run while compiling (OPTIMIZE.md O24): it isn't sent to a helper instead (Task 4).

## Shared test sources

In `crates/mist/tests/suite/remote.rs`, for Tasks 2 to 4. `seed` is null, so 0. `COLLATZ` on `(1, 60)` gives 1438, and `DIGITS` with 80 laps gives 1988.

```rust
const COLLATZ: &str = "expose seed: number;
func collatz(from: number, to: number) -> number {
    let mut total = 0;
    for k in from..to {
        let mut x = k;
        while x != 1 { x = if x % 2 == 0 { x / 2 } else { 3 * x + 1 }; total += 1; }
    }
    total
}\n";
const DIGITS: &str = "let mut total = 0;
for k in 0..(s + 80) {
    let mut x = k * 7919;
    while x > 0 { total += x % 10; x = div_floor(x, 10); }
}\n";
```

---

### Task 1: What the program does to the world stays after a wait that may stop it

**Files:** modify `crates/mist/src/calls/schedule.rs`, `docs/CALLS.md` (C7 "Stopping"), `CHANGELOG.md` (Fixed); test in `crates/mist/tests/suite/remote.rs`.

**Interfaces:**
- Produces: `Role::Finish { helper: Name, stops: bool }`, `stops` being the wait's second argument, and false for a read.

- [ ] **Step 1: Write the failing test** `nothing_shows_before_a_helper_that_stops`:

```rust
let source = "expose seed: number;
    link display = message1;
    func risky(n: number, m: number) -> number {
        let mut data = [3, 1, 4, 1, 5, 9, 2, 6]; let mut t = 0;
        for k in 0..n { let i = (k * k + m) % 9; t += data[i]; data[(i + 1) % 8] = t % 7; }
        t
    }
    func digits(n: number) -> number {
        let mut total = 0;
        for k in 0..n { let mut x = k * 7919; while x > 0 { total += x % 10; x = div_floor(x, 10); } }
        total
    }
    let s = seed; let a = risky(s + 300, s + 1);
    print(\"after\"); display.print_flush(); print(a, digits(s + 80));";
let output = compiled(&format!("{LOGIC2}{source}"));
assert_eq!(output.helpers.len(), 1);
let (_, outcome) = right(source, &output);
assert_eq!(outcome.ending, Ending::Stop);
assert_eq!(outcome.printed.concat(), "");
assert!(outcome.log.is_empty(), "{:?}", outcome.log);
```

- [ ] **Step 2:** `cargo test -p mist --test suite nothing_shows_before` fails: it prints "after".
- [ ] **Step 3: Implement.** In `scheduled`, a finish with `stops` also gets an edge from `last_ordered` and becomes `last_ordered`. It isn't `hard`, so `free` calls still pass it.
- [ ] **Step 4:** the test passes, and so does `a_helper_that_stops_stops_the_program`.
- [ ] **Step 5:** update C7 and the changelog, run the constraints' commands, commit `fix(calls): show nothing before a helper that stops (CALLS.md C7)`.

### Task 2: Waits cross blocks

**Files:** create `crates/mist/src/calls/delay.rs`; modify `calls/mod.rs`, `calls/schedule.rs`; test in `remote.rs`.

**Interfaces:**
- Consumes: `Role` of Task 1; `Dominators`, `loops`.
- Produces:
  - in `schedule.rs`: `pub(super) struct Callees { pub free: FxHashSet<Name>, pub quiet: FxHashSet<Name> }`, and `pub(super) fn quiet(program: &Program, talks: impl Fn(&Function) -> bool) -> FxHashSet<Name>`: the functions for which `talks` is false, through everything they call
  - `scheduled(instrs: Vec<Instr>, callees: &Callees, links: &Links) -> Vec<Instr>`; `role` takes `&Callees` too
  - in `delay.rs`: `pub(super) struct Delayed { pub helper: Name, pub from: BlockId, pub to: BlockId, pub between: Vec<BlockId> }` and `pub(super) fn delay_waits(f: &mut Function, callees: &Callees, links: &Links) -> Vec<Delayed>`
  - `pub fn schedule(program, free)` keeps its signature: it finds `quiet` itself, a function talking if it has a step of the protocol, `RUN` or `JOIN`

- [ ] **Step 1: Write the failing tests.** A helper `fn waiting(source: &str, moved: &[&str]) -> Vec<Vec<Name>>` does what `on_helper` does up to its first `schedule`, then gives, for each block of any function with a `remote.wait`, the names of its `mindustry` instructions. "Crossed" means that no such block has a `Building.write_var`; "stayed" that one has.

| Test | Program after `COLLATZ` and `let s = seed; let a = collatz(s + 1, s + 60);` | Expected |
|---|---|---|
| `a_wait_crosses_a_loop` | `DIGITS`, `print(a, " ", total);` | crossed |
| `a_wait_crosses_a_branch` | `if s >= 0 { print("on "); } print(a);` | crossed |
| `a_wait_crosses_a_function_that_commands_units` | `ubind @poly as u { go(u, s); } print(a);`, with `func go(u: Unit, x: number) { for k in 0..(x + 5) { u.move(k, x); } }` | crossed |
| `a_wait_stays_before_a_use_on_one_side` | `if s >= 0 { print(a); } print("x");` | stayed |
| `a_wait_stays_before_an_early_return` | none of it: after `COLLATZ`, `func pass(s: number) { let a = collatz(s + 1, s + 60); if s > 5 { print("no"); return; } print(a); } pass(seed);` | stayed |
| `a_wait_stays_before_a_loop_that_uses_it` | `for k in 0..(s + 3) { print(a); }` | stayed |

  And `a_wait_stays_within_its_lap`, with this after `COLLATZ`, crossed, and `on_helper` printing `1493`:

```rust
"let s = seed; let mut sum = 0;
 for j in 0..(s + 10) {
     let a = collatz(s + 1 + j, s + 12 + j);
     let mut x = (j + 3) * 791900019;
     while x > 0 { sum += x % 10; x = div_floor(x, 10); }
     sum += a;
 }
 print(sum);"
```

  Each of the others also runs with `on_helper` and prints what `expected` gives. The first prints `1438 1988`.

- [ ] **Step 2:** `cargo test -p mist --test suite a_wait_` fails on the crossing tests.
- [ ] **Step 3: Implement.** A call to a `quiet` function is `Role::Other`, not a barrier; `free` goes first. The **group** is a wait without `stops`, its helper's reads up to the next start, and each `raw != 0` that `remote::read` adds for a bool. It can leave block `b` if nothing after it in `b`, the terminator included, uses its values, is a step with that helper, or is a barrier. Then:

```text
open = successors of b;  passed = [];  best = none
while open isn't empty:
    if open = {x}, b dominates x, and x is in the same loops as b:
        best = (x, passed so far)
    x = the open block in the most loops; of those, the first in rpo
    stop if x ends with Return or End, uses the group's values (edge arguments
        included), has a step with the helper or a barrier,
        or has an edge to b or to a block before b in rpo
    move x from open to passed; open += its successors that aren't passed
```

  The last `best` wins, and the group goes to the front of that block, groups from one block in their order. `schedule` calls `delay_waits` for a function before it orders its blocks, so a block that received a wait is ordered too.
- [ ] **Step 4:** the new tests pass, and all of `remote::` and `calls::`.
- [ ] **Step 5:** run the constraints' commands, commit `perf(calls): wait for a helper only where its result is needed (CALLS.md C13)`.

### Task 3: The estimate follows waits across blocks

**Files:** modify `crates/mist/src/calls/placement.rs`, `calls/remote.rs`, `docs/CALLS.md` (C13 after C8, "At once", "The estimate", the table), `docs/guide/several-processors.md`, `CHANGELOG.md`; test in `remote.rs`.

**Interfaces:**
- Consumes: `delay_waits`, `Delayed`, `Callees`, `quiet`.
- Produces: in `remote.rs`, `pub(super) fn expand_calls(f: &mut Function, remotes: &IndexMap<Name, Remote>, signals: &FxHashMap<Name, Signal>)`, the loop now in `call_remotely`, which uses it. The estimator uses it instead of its own copy.

- [ ] **Step 1: Write the failing test** `helpers_run_while_the_program_loops_and_branches`. For each of the two programs, `COLLATZ` followed by

```rust
[
    (format!("let s = seed; let a = collatz(s + 1, s + 60); {DIGITS} print(a, \" \", total);"), "1438 1988"),
    (format!("let s = seed; let a = collatz(s + 1, s + 60); if s >= 0 {{ print(\"on \"); }} {DIGITS} print(a, \" \", total);"), "on 1438 1988"),
]
```

  assert, with `output = compiled(LOGIC2 + source)`:

```rust
assert_eq!(output.helpers.len(), 1);
let (together, outcome) = right(&source, &output);
assert_eq!(outcome.printed.concat(), expected);
assert!(together * 6 < ticks(&source, Kind::Logic) * 5);
```

- [ ] **Step 2:** `cargo test -p mist --test suite helpers_run_while` fails: no helper is used.
- [ ] **Step 3: Implement.** In `ticks`, a function that calls a remote is cloned, expanded, and given to `delay_waits`; one without is timed as now. Blocks are timed in rpo. `block` takes how long each helper stays busy on entry, and gives the block's time and what each helper has left at its end. For each `Delayed`, the work left on entry to `to` is

  `max(0, left at the end of from − Σ over between of time[x] · runs[x] / runs[from])`.

  A block that `runs` 0 times counts 0.
- [ ] **Step 4:** the test passes, and so does the 10% check in `calls_to_different_helpers_run_at_once`.
- [ ] **Step 5:** `mist-bench bench --compare before.json` shows no program with more ticks or instructions, and compiling `bench/parallel.mist` takes at most 1.2 times as long as before (`hyperfine`, or `time` over 5 runs). If it is slower, keep the expanded clone per function for one assignment.
- [ ] **Step 6:** update the documents. C13 states the rules of the spec. The guide says that the main processor goes on with loops, branches and unit commands while a helper runs, and waits where the result is needed. Commit `perf(calls): place functions by what runs before their waits (CALLS.md C13)`.

### Task 4: Loops outside functions become functions

**Files:** create `crates/mist/src/calls/extract.rs`, `bench/open_loops.mist`; modify `calls/mod.rs`, `driver.rs`, `docs/CALLS.md` (C14, the table, "Which functions"), the guide, `CHANGELOG.md`, golden files; test in `remote.rs`.

**Interfaces:**
- Consumes: `is_pure`, `offloadable`.
- Produces: `pub fn extract_loops(program: &mut Program) -> Vec<Name>`: the functions made, named `<function>.loop<n>`, from 1 in the order of the function's blocks (`main.loop1`).

- [ ] **Step 1: Write the failing tests.**
  - `two_loops_outside_functions_run_at_once`: `expose seed: number; let s = seed;`, the body of `collatz` for `(s + 1)..(s + 60)` summing into `steps`, `DIGITS`, then `print(steps, " ", total);`. Asserts as in Task 3, printing `1438 1988`.
  - `a_loop_runs_before_what_prints_a_result`: `COLLATZ`, `let s = seed; print(collatz(s + 1, s + 60), " ");`, `DIGITS`, `print(total);`. Asserts as in Task 3, printing `1438 1988`.
  - `loops_that_touch_the_world_or_arrays_stay`: `extract_loops` on `optimized(source)` gives nothing for a loop that prints, one that reads an array, and one that uses `@thisx`; and `["main.loop1"]` for `DIGITS`.
  - `a_loop_done_while_compiling_uses_no_helper`: `let mut t = 0; for k in 0..50 { t += k * k; } print(t);` with `LOGIC2` has no helpers, prints `40425`, and has the same text as without the declaration.
- [ ] **Step 2:** `cargo test -p mist --test suite remote::` fails on the first three, which don't compile or use no helper.
- [ ] **Step 3: Implement `extract_loops`.** It looks at `main` and at each function that isn't `is_pure`, largest loop first, again until none is left. A loop qualifies when:
  - it has one edge in (`Loop::entry`), and all its edges out go to one block `x`
  - its instructions are `op`s, copies and calls to pure functions, on scalars only
  - the function made of it passes `is_pure`, which rejects `@thisx` and the like

  The new function is a clone of the old one, so value ids stay, with other `order`, `params` and `results`:
  - **parameters:** the values used in the loop, or on its edge in, that are defined outside it, by id
  - **blocks:** an entry that jumps to the header with the edge's arguments, the loop's blocks in rpo, and a block that returns its parameters: `x`'s, then the values defined in the loop and used outside it

  In the old function, the edge in goes to a new block: the call, then a jump to `x` with the results for its parameters. A value used outside keeps its id as a result of the call, which is now its only definition. Run `verify` on the program in the tests.
- [ ] **Step 4: Use it in `driver::with_helpers`.** The estimator, `candidates`, `actors` and `Parts::base` take the program with loops extracted. `Parts` gets `whole: &Program`, the original, which `Parts::main` gives for an empty assignment (Goal 4), and `loops: Vec<Name>`. After the calls are remote and scheduled, `Parts::main` marks the `loops` left in the program `inline`; every `helper(…)` program gets the same.
- [ ] **Step 5:** the tests pass. A test of `remote::` that expected a certain placement may change only if its program takes fewer ticks; say so in the commit.
- [ ] **Step 6: The benchmark.** `bench/open_loops.mist`, on `processors { logic: 2 }`: Task 3's second program. Write the golden files with `MIST_GOLDEN=update cargo test -p mist --test suite golden`. Only programs with `processors` may differ in `git diff --stat crates/mist/tests/golden`. `mist-bench bench --compare before.json` shows none with more ticks or instructions.
- [ ] **Step 7:** update the documents. C14 states what qualifies, and that loops that stay are inlined back. The guide says that such a loop needs no function of its own to run on a helper, and that the connection map calls it `main.loop1`. Commit `perf(calls): run loops outside functions on helpers (CALLS.md C14)`.
