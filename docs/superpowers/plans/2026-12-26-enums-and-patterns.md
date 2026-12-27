# Enums and Patterns Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Variants that hold values, generic enums, `Option` and `Result`, and patterns that take values apart.

**Architecture:** An enum with a variant that holds values is a struct to everything after the parser: a field `#` with the variant (an enum of the same name, for its numbers) and a field `Circle.0` for each value. Moves, leaves, generics, storage and cycles then need nothing new. Patterns get one checker with an exhaustiveness test over nested values, and one lowering, for `match`, `let`, `if let` and `while let`.

**Tech Stack:** Rust 2024, no new crates.

**Spec:** docs/superpowers/specs/2026-12-26-language-gaps-design.md, step 1

## Global Constraints

- Programs that compile now still compile, and run no more instructions (`mist-bench bench --compare`).
- The checker reports every error and never a cascade (S15). The output is the same on every run.
- Each decision goes in its spec with a number, in the summary table, and in the guide.
- An enum without values stays one number, copied, comparable and usable as a constant.

## Decisions

- **D32, S33: values of variants.** `enum Shape { Circle(number), Rect(number, number), Empty }`, made with `Shape::Circle(2)`. It moves and can't be compared, like a struct. Such an enum gives no variant a number, and `number(e)` doesn't take it.
- **D33, S34: patterns.** Besides those of D14: `(p, q)`, `Shape::Circle(p)`, `Point { x, y: p, .. }`, and a name, which binds the value (`mut n` to change it). A name that starts with a capital is always a constant, so a mistyped one is an error and not a pattern that matches everything. Alternatives with `|` bind nothing.
- **S34: what a match takes.** A pattern that binds a part of a move type moves the whole value matched. Through a reference that is an error that names `copy`. `match` looks through a reference.
- **D34: `if let`, `while let`, `let … else`.** The first two are a `match` with a second arm `_`. The `else` of a `let` must leave (`return`, `break`, `continue`, `stop()`).
- **S35: `Option<T>` and `Result<T, E>`** are enums of the library, in a file of their own that is read when the program names one and doesn't declare it. Variants are always written with their type.

## Review Focus

- A payload that is an array or a struct, matched and bound: the binding is a copy that later writes to the original don't change.
- A variable matched in a loop and assigned another variant in an arm: each lap sees the new value.
- A guard that fails after names were bound: the next arm sees the original values.
- `break` and `continue` inside `while let` act on that loop.
- A program that declares its own `Option` keeps it.

---

### Task 1: Values in variants

**Files:** Modify `syntax/{ast,parser,printer,walk}.rs`, `semantics/analysis.rs`, `semantics/checker/{declarations,generics,expressions,calls,constants}.rs`, `ir/lower/{calls,expressions}.rs`. Test `tests/suite/enums.rs` (new).

**Produces:** `ast::Enum { name, variants, data: Option<Struct> }`, `ast::Variant.fields: Vec<TypeExpr>`; `StructInfo.variants: Option<IndexMap<Str, usize>>` (values of each); `analysis::{TAG, payload(variant, n) -> Str}`.

- [ ] Tests: `Shape::Circle(2)` and generic `Maybe::Some(1)` check; wrong counts, wrong types and unknown variants give exactly one error each. Run, fail.
- [ ] Implement. Run, pass. Commit.

### Task 2: Patterns

**Files:** Modify the same, and `semantics/checker/{patterns,statements}.rs`, `semantics/flow.rs`. Create `semantics/checker/coverage.rs` (exhaustiveness).

**Produces:** `PatternKind::{Bind, Tuple, Struct}`, `PatternKind::Variant.fields`; `StmtKind::Destructure`; `Pattern::each(&self)`; `coverage::missing(rows, pattern, types) -> Option<Vec<Pat>>`.

- [ ] Tests assert literal output for nested patterns, guards, the five lines of Review Focus, and the exact error lists for missing and unreachable arms. Run, fail.
- [ ] Implement. A match on a plain value keeps its lowering. Run, pass. Commit.

### Task 3: `if let`, `while let`, `let … else`

- [ ] Tests: literal output, `break` in `while let`, an `else` that goes on is an error, a pattern that always matches in `if let` is an error. Run, fail, implement, pass. Commit.

### Task 4: `Option` and `Result`

**Files:** Create `syntax/option.mist`. Modify `syntax/parser.rs`, `semantics/checker/*` where the library's file is told apart.

- [ ] Tests: `is_some`, `is_none`, `unwrap_or`, `unwrap`; `is_ok`, `is_err`; a program with its own `Option`; both libraries in one program. Run, fail, implement, pass. Commit.

### Task 5: Tools and documents

**Files:** `crates/mist-lsp/src/*`, `editors/*` where the grammar is, `docs/{GRAMMAR,SEMANTICS,IR,DOCS,README,TODO}.md`, `docs/guide/{structs-and-enums,control-flow}.md`, `CHANGELOG.md`.

- [ ] Hover, completion, rename and outline know variants with values and bound names. The specs have D32–D34 and S33–S35 with their summary rows. The guide teaches them.
- [ ] Everything in CLAUDE.md under *Commands* passes, and `bench --compare` shows no program that runs more instructions. Commit.
