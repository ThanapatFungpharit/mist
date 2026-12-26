# Collections Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Index arrays by content and enums, and keep values by any key in a `Map<K, V, CAP>`.

**Architecture:** An index of a content type stands for its id, which the compiler knows for a constant and `sensor @id` gives otherwise; an enum stands for its number (S25). `Map` is a struct of the library, written in Mist like `Vec` (S31). For few keys, going over them in order is the fewest instructions.

**Tech Stack:** Rust 2024, the `mist` crate.

**Spec:** docs/superpowers/specs/2026-12-26-language-gaps-design.md, step 6

## Global Constraints

- Programs that compile now still compile, and run no more instructions.
- Every error, never a cascade (S15); the same output on every run; the docs and their tables change with the code.
- A program that has a `Map` of its own keeps it, as with `Option` (S35).

## Review Focus

- `stock[item]` where `item` is `null`: it stops the program, as an index out of range does.
- An enum with numbers of its own, some below 0 or far apart.
- A full `Map`, and `remove` of the first, the last and the only key.
- `Map` with keys that `==` compares part by part: structs, tuples and enums with values.
- A program that uses `Map` and declares an `Option` of its own.

---

### Task 1: content and enums as indices (SEMANTICS S49)

- [ ] `stock[@copper]`, `stock[item]`, `cost[Mode::Fast]` on any array and `Vec`. `Array<number, Item>` and `[0; Item]`: a type in the place of a length is how many values it has.
- [ ] A constant index is known while compiling, in constants too. The id of content lies within its table, so its bounds need no test; one that may be `null` is tested outside of `unsafe`.
- [ ] A keyed array at base 0 of the index's own category takes the content's name without a `lookup`.
- [ ] Errors: a type without a number of values as a length; an enum with values or with numbers below 0.

### Task 2: `Map<K, V, CAP>` (SEMANTICS S50)

- [ ] `new`, `set`, `get` (an `Option`), `get_or`, `has`, `remove`, `clear`, `is_empty`, `is_full`, `key_at`, `value_at`, and `len`. The entries keep the order in which their keys were first set, but `remove` puts the last one in the place of the one that it takes.
- [ ] Errors: making one by hand, a key that can't be compared.

Each task: tests of literal output (also added to `behavior::programs()`), tests of the exact errors, docs with their tables, the guide, the changelog, the editors, clippy, a commit. After the last: the whole suite, `bench --compare` and the JetBrains tests.
