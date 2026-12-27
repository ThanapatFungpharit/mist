# Text and Constants Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Formatted text in `print`, constants of every type that has a value, constants in `impl`, functions in constants, and `[e; N]` for elements that move.

**Architecture:** An f-string is lexed into its parts and parsed as a list of expressions, which only `print` takes. `Constant` gains arrays and structs. An evaluator over the syntax tree runs functions in constants. A constant array that is indexed with a value known only at run time is one array of the program, set where it starts, and reaches functions as a hidden `&` parameter, so every pass sees what it sees today.

**Tech Stack:** Rust 2024, no new dependencies.

**Spec:** `docs/superpowers/specs/2026-12-26-language-gaps-design.md`, step 2

## Global Constraints

- Programs that compile now still compile, and run no more instructions.
- Every error is reported, and none cascades (S15). The output is the same on every run.
- Decisions: GRAMMAR D35 (f-strings), D36 (`const` in `impl`); SEMANTICS S36 (f-strings), S21 extended (constants), S8 extended (`[e; N]`).

## Review Focus

- `{` in an ordinary string stays text: only `f"…"` has parts.
- A `}` or a string inside a part, `f"{names[f(1)]} {"}"}"`, ends nothing early.
- A function in a constant that never ends is an error, not a compiler that hangs.
- A constant array used in a function that is called in a loop isn't set again on every call.
- A constant struct used twice isn't moved the first time.

---

### Task 1: f-strings

**Files:** `syntax/{tokens,lexer,parser,ast,printer,walk}.rs`, `semantics/checker/{expressions,calls}.rs`, `ir/lower/calls.rs`, `tests/suite/text.rs` (new).

- [ ] Tests: `print(f"{n} items");` prints `3 items`; `{{` and `}}` are braces; nested strings and calls; a part of a type that `print` rejects is one error at the part; `let s = f"…";` is an error naming `print`; unterminated `{`. Run, fail.
- [ ] Lexer: `f"` yields `FormatStart`, the tokens of each part between `FormatText` tokens, and `FormatEnd`. `ExprKind::Format(Vec<Expr>)`, its text parts `ExprKind::Str`. `print` flattens it. Run, pass. Commit.

### Task 2: constants with parts

**Files:** `semantics/constants.rs`, `semantics/checker/constants.rs`, `semantics/flow.rs`, `ir/lower/{mod,calls,expressions,places}.rs`.

**Interfaces:** `Constant::{Array(Vec<Constant>), Struct { name: Str, fields: Vec<Constant> }}`; tuples and enums with values are structs, as in `Type`.

- [ ] Tests: `const A = [1, 2, 3]; print(A[1], A.len, A[i])` in `main` and in a function; an array of structs; `for x in A`; a struct's field as an array length; `A[0] = 1` is an error; used twice. Run, fail.
- [ ] Implement. A field or element that is known folds to its value. Otherwise the array is a hidden `&` parameter of each function that uses it. Run, pass. Commit.

### Task 3: `const` in `impl`

- [ ] Tests: `impl Tank { const MAX = 10; }` gives `Tank::MAX`, in patterns and lengths, across modules with `export`; a clash with a function or a variant is an error; one in a generic `impl` is an error that says so. Run, fail, implement, pass. Commit.

### Task 4: functions in constants

**Files:** `semantics/evaluate.rs` (new).

- [ ] Tests: recursion, loops, `match`, arrays and structs in a function called by a constant; `print` or `@time` in it is an error that names it; one that never ends is an error; defaults of parameters. Run, fail.
- [ ] An evaluator of checked syntax with a limit of 1,000,000 steps. Run, pass. Commit.

### Task 5: `[e; N]` that copies, tools and documents

- [ ] Tests: `[[0; 3]; 3]`, `[Point { x: 0 }; 2]`, `[v; 2]` of a variable copies it and moves it once. Run, fail, implement, pass.
- [ ] The language server, both editors, specs, guide and changelog. Everything in CLAUDE.md under *Commands* passes, and `bench --compare` shows no regression. Commit.
