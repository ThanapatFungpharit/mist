# `processors` Declaration Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `processors { … }` replaces `#[parallel(…)]` and `#[world]`, and `#[…]` is left free for Rust-style attributes.

**Architecture:** A new top-level item, parsed like `remote`. The checker turns it into an `Allocation` that lists the main processor's kind and each helper by block name, or into `Analysis::world`. The parser refuses every `#[…]`, with the declaration to write for the two old ones, so attributes leave the syntax tree.

**Tech Stack:** Rust 2024 (the workspace), Tree-sitter for Zed, Kotlin for JetBrains.

**Spec:** `docs/superpowers/specs/2026-12-26-decentralized-processors-design.md`, step 1. Steps 2 to 5 get a plan each, once the step before is done: each builds on what the last one measured.

## Global Constraints

- No generated MLOG changes. The golden files differ only where they are named after or quote the source.
- `processors` is a keyword; `main`, `micro`, `logic`, `hyper` and `world` are not.
- Count form: exactly one kind, from 1 to 32 processors, the main one included.
- Helpers are ordered fastest first, then by number, whatever order they are written in: placement breaks ties by it.
- Errors report everything once and never cascade (SEMANTICS.md S15). Tests assert exact lists.
- The documents, guide and changelog change with the behavior.
- Nothing is committed until the user asks.

## Review Focus

1. `remote w = processor2 { … }` with `processors { logic: 3 }`: helpers are `processor3` and `processor4` (Task 1).
2. `processors { main: logic, processor1: micro }` with `link other = processor1;`: an error at the entry, not two uses of one block (Task 1).
3. An old mixed `#[parallel(hyper = 1, logic = 2)]` in a program that links `processor1`: the line to write starts at `processor2` (Task 1).
4. The declaration below other statements, or written slowest first: the same program as at the top, fastest first (Task 1).
5. A world file being typed, `processors { main: world } let x = `: the editor still offers what only a world processor has (Task 2).

---

### Task 1: The compiler

**Files:**
- Modify: `crates/mist/src/syntax/{tokens,ast,parser,printer,walk}.rs`, `crates/mist/src/processors.rs`, `crates/mist/src/semantics/analysis.rs`, `crates/mist/src/semantics/checker/{mod,declarations,calls}.rs`, `crates/mist/src/driver.rs`, `crates/mist-bench/src/bench.rs`
- Modify: `bench/{parallel,mixed_kinds}.mist`, `examples/10_helper_processors.mist`
- Test: `crates/mist/tests/suite/{remote,checker,world,modules,examples}.rs`, `processors.rs` unit tests

**Interfaces, produced:**

```rust
// syntax::ast
ItemKind::Processors(Processors)
pub struct Processors { pub entries: Vec<ProcessorEntry> }
pub struct ProcessorEntry { pub span: Span, pub name: Str, pub value: ProcessorValue }
pub enum ProcessorValue { Kind(Str), Count(Number) }

// processors
impl Kind { pub fn named(name: &str) -> Option<Kind> }
pub struct Allocation { pub main: Kind, pub helpers: Vec<Helper> }
impl Allocation {
    pub fn new(main: Kind, helpers: Vec<(u64, Kind)>) -> Allocation;   // sorts
    pub fn of_kind(kind: Kind, count: u32, linked: u64) -> Allocation;
    pub fn of_counts(counts: &[(Kind, u32)], linked: u64) -> Option<Allocation>; // main is the fastest
    pub fn declaration(&self) -> String;  // `processors { logic: 4 }`, or each by name
}
pub fn number(block: &str) -> Option<u64>;  // `processor2` is 2
```

`Attribute`, `AttributeArg`, `Program::attributes`, `Allocation::{count, total, main(), helpers()}` are removed.

- [x] **Step 1: Write the failing tests**

Parsing, in `remote.rs`:

| Source | Printed, or the error |
|---|---|
| `processors { main: hyper, processor1: logic, }` | `(processors (main hyper) (processor1 logic))` |
| `processors { logic: 4 }` | `(processors (logic 4))` |
| `processors { main }` | `expected ':' after the processor's name` |
| `processors { main: 'x' … }`-like values | `expected a kind such as 'logic', or a number of processors` |
| `#[parallel(logic = 4)]` | `processors are a declaration, not an attribute:\n  processors { logic: 4 }` |
| `#[parallel(hyper = 1, logic = 2)] link a = processor1;` | `…\n  processors { main: hyper, processor2: logic, processor3: logic }` |
| `#[world]` | `…\n  processors { main: world }` |
| `#[inline] func f() { }` | `unknown attribute 'inline': Mist has none yet` |

Checking, in `remote.rs`, each the whole error list:

| Entries | Error (rule) |
|---|---|
| two declarations | `the processors are already declared` (D30) |
| none | `name the main processor, as in 'processors { main: logic }'` (D30) |
| `main: hyper, logic: 2` | `give the kind of each block, as in 'main: hyper', or one count, as in 'logic: 4', not both` (D30) |
| `fast: 2` | `'fast' isn't a kind of processor; use 'micro', 'logic' or 'hyper'` (D30) |
| `main: fast` | `'fast' isn't a kind of processor; use 'micro', 'logic', 'hyper' or 'world'` (D30) |
| `logic: 0`, `1.5`, `33` | `'logic' must be a whole number of processors, from 1 to 32` (D30) |
| `logic: 1, logic: 2` | `'logic' is given twice` (D30) |
| `hyper: 1, logic: 2` | `name each processor when their kinds differ:\n  processors { main: hyper, processor1: logic, processor2: logic }` (D30) |
| `worker: logic`, `processor0: logic` | `'…' isn't a processor; name 'main', or a linked block such as 'processor1'` (D30) |
| `processor1: logic` | `'main' is missing: give the kind of the processor that runs the program, as in 'main: logic'` (D30) |
| `main: logic, processor1: micro` with `link other = processor1;` | `block 'processor1' is already linked as 'other': a helper is a block of its own` (D30) |
| `main: logic, processor1: world` | `a world processor can't be a helper` (W10) |
| `main: world, processor1: logic`; `world: 1` | `a world processor has no helpers`; the second adds `: write 'processors { main: world }'` (W10) |

Compiling: `main: micro` runs on a micro processor with the helper given; `processors { main: hyper, processor3: micro, processor1: logic }` orders its helpers `processor1`, `processor3`; Review Focus 1 and 4. In `modules.rs`: a module with the declaration gets `a module only declares functions, types and constants: processors go in the program that imports it`.

- [x] **Step 2: Run them; they fail** — `cargo test -p mist --test suite remote::`
- [x] **Step 3: Implement** the interfaces above. `#[` is refused in `Parser::program`. Main missing, wrong or a world processor still leaves the rest of the program checked; any error leaves `allocation` at `None`. `only_world` says `write 'processors { main: world }'`.
- [x] **Step 4: Convert** the benchmarks, example 10, `bench.rs::alone`, and every test source with an attribute.
- [x] **Step 5: Run** `cargo test -p mist` and `cargo test -p mist-bench`; all pass, golden files included.

### Task 2: The language server

**Files:** Modify `crates/mist-lsp/src/{outline,index,fixes,recovery}.rs`; test `crates/mist-lsp/tests/features.rs`

- [x] **Step 1: Tests.** `world_operations_complete_in_a_world_file` and `a_module_is_imported` with the declaration: an import goes below a `processors` declaration that starts the file. The names in `processors` need no semantic color of their own.
- [x] **Step 2: Implement.** The declaration has no outline entry, as imports have none. `is_declaration` knows its keyword.
- [x] **Step 3: Run** `cargo test -p mist-lsp`.

### Task 3: The documents

**Files:** `docs/{GRAMMAR,CALLS,MINDUSTRY,DECISIONS,DOCS,CODEGEN,README}.md`, `docs/guide/{several-processors,world-processors,troubleshooting}.md`, `README.md`, `examples/README.md`, `CHANGELOG.md`, comments in `crates/`

- [x] **Step 1:** D17 becomes the reservation of `#[…]`; new **Decision D30** has the grammar rule and the table of forms; both summary rows. C8, W10 and V8 use the declaration.
- [x] **Step 2:** Guides: the declaration, both forms, and the link order it fixes. The changelog entry is marked **Breaking**.
- [x] **Step 3: Run** `cargo test -p mist --test suite guide::` and `parser::`. `git grep -nE '#\[(parallel|world)'` finds only D17, the changelog, the design, this plan, and the code and tests of the errors.

### Task 4: The editors

**Files:** `editors/zed/tree-sitter-mist/{grammar.js,src/*,test/corpus/mist.txt}`, `editors/zed/languages/mist/{highlights,outline}.scm`, JetBrains `MistTokens.kt`, `MistHighlighting.kt`, `MistPluginTest.kt`, `Mist World File.mist.ft`

- [x] **Step 1:** `processors_declaration` with `processor_entry` (`name`, `value`); attributes leave the Zed grammar, as they leave the compiler's. `tree-sitter generate`.
- [x] **Step 2:** JetBrains: the keyword, the template and the color demo. `#[name]` keeps its color there, for the attributes to come.
- [x] **Step 3: Run** `tree-sitter test`, `cargo test` in `editors/zed`, and the plugin's tests if Gradle can run here.

### Task 5: The whole

- [x] Every program's MLOG is the same as before (`mist-bench mlog` against the saved baseline), and `mist-bench bench --compare` shows no change.
- [x] `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`.
- [x] The command line shows the errors well: `mist` on an old mixed program and on a mixed count.
