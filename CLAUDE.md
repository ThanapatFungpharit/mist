# Mist

A compiler from Mist, a small statically typed language, to Mindustry Logic (MLOG). Rust (edition 2024), in one Cargo workspace. Independent work (speed levels, loop layouts, the tail-duplication beam) runs on threads with `rayon`; collect results in input order so the output never depends on thread timing.

## Commands

```sh
cargo test --workspace                                  # all of these must pass
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
cargo test -p mist --test suite checker::               # one module of the suite, or part of a test's name
cargo run --release -p mist-cli -- examples/08_primes.mist   # compile to MLOG on stdout (see --help)
cargo run --release -p mist-bench -- run FILE           # compile and run a program: steps and output, as JSON
cargo run --release -p mist-bench -- estimate           # how well the estimate of how often lines run matches (G11)
MIST_GOLDEN=update cargo test -p mist --test suite golden    # write the golden files again
make install                                            # install `mist`; `make uninstall` removes it
```

## Crates

- `crates/mist`: the compiler, `mist::compile(source, &Options)`.
- `crates/mist-vm`: the reference interpreter, the MLOG emulator and the game world they share. For tests and measuring only.
- `crates/mist-lsp`: the language server (LSP.md). One module for each feature, without protocol types; only `server` speaks the protocol.
- `crates/mist-cli`: the `mist` binary.
- `crates/mist-bench`: `bench`, `estimate`, `mlog`, `run` and `emulate`, for work on the compiler.

## Pipeline

`driver::compile` runs, in order (DOCS §7.1):

1. `syntax`: lexer, parser, AST (GRAMMAR.md)
2. `semantics`: `checker` (types, places, borrows) and `flow` (initialization, moves) (SEMANTICS.md)
3. `ir::lower`: AST to SSA IR (IR.md). `mist_vm::interpreter` is the **reference interpreter**
4. `opt`: SCCP, GVN, LSE, DCE, loops, unrolling, peephole (OPTIMIZE.md)
5. `calls`: inlining, call planning, helper processors (CALLS.md)
6. `storage`: where each array lives: variables, keyed, memory, packed, tables (STORAGE.md)
7. `codegen`: `emit` to MLOG, `post` MLOG-level passes (CODEGEN.md). `mist_vm::emulator` runs MLOG

`analysis` holds what only reads the IR (dominators, loops, ranges, frequencies, liveness), and `mlog` MLOG's values, text and arithmetic. Each module uses only those before it: `source`, `numbers`, `docs`, `syntax`, `mlog`, `semantics`, `ir`, `analysis`, `opt`, `storage` and `calls`, `codegen`, `driver`. Keep it free of cycles.

The compiler tries several speed levels and keeps the fastest program that fits the 1,000-instruction limit.

## The docs

- `docs/README.md` is the index. The specs in `docs/` say what the language and the compiler do; `docs/DOCS.md` is the overview of the target and the architecture. The others have numbered decisions: GRAMMAR `D#`, SEMANTICS `S#`, IR `I#`, STORAGE `M#`, CALLS `C#`, CODEGEN `G#`, OPTIMIZE `O#`, LSP `L#`, MINDUSTRY `W#`, DECISIONS `V#`. Code cites them in docstrings and comments, as in `(SEMANTICS.md S19)`. Keep the citations accurate.
- A behavior change updates the matching doc and its summary table in the same change, and the guide if it teaches that. Keep decision names, section numbers and file names: errors, `mist explain` and comments cite them. TODO.md lists open work only.
- `docs/guide/` teaches the language to users. Every `mist` block there and in README.md is a whole program, checked by `crates/mist/tests/suite/guide.rs`, as is the `output`, `errors` or `mlog` block right after it. The same tests check links, the index, and that MINDUSTRY.md and SEMANTICS.md name everything built in.
- Every Mist example in DOCS.md, GRAMMAR.md, SEMANTICS.md and MINDUSTRY.md must parse (`crates/mist/tests/suite/parser.rs`).

## Goals

- **Speed is the only optimization objective:** minimize the number of MLOG instructions *executed*. Code size is only the hard 1,000-line limit, so growing code is fine when it runs fewer instructions. Measure with `cargo run --release -p mist-bench -- bench --json FILE` and `--compare FILE`.
- Optimizations must be general compiler changes. Never special-case a benchmark program or edit generated MLOG by hand (`research/mindcode-bench/run.py` compares against Mindcode).

## Conventions and pitfalls

- **Testing correctness:** the suite's `behavior` and `codegen` modules mostly check that optimized code, the reference interpreter and the emulator agree. They all share `ir::lower`, so a lowering bug passes them. For a semantics fix, add a test that asserts the literal printed output.
- **Golden files:** `crates/mist/tests/golden` holds the output for every program of the repository. A change to the MLOG shows in their diff: write them again, and check with `mist-bench bench --compare` that nothing runs more instructions.
- **Checker diagnostics (S15):** report every error, but never a cascade. An expression that failed gets the error type, which is accepted everywhere. Check for it before reporting a mismatch. Tests assert the exact error list.
- **Rules:** each error names the decision or section it is about, `self.error("S17", …)`, which `mist --docs` and `mist explain` look up in the docs. A test checks that the docs have it.
- **Side tables** produced by the checker and read by lowering are keyed by `NodeId`. IR values, blocks and arrays are `ValueId`, `BlockId` and `ArrayId`, indices into their function's or program's arenas.
- **References** are copy-in/copy-out (DOCS §7.3). A borrowed place is resolved at its argument but copied in after all arguments are evaluated. The borrow rules (SEMANTICS §7) are what make copying indistinguishable from aliasing; keep them that way.
- **Order:** the output must be the same on every run. Iterate over an `IndexMap` or sorted ids, never a hash table (clippy's `iter_over_hash_type` is an error), and break ties explicitly. Add floats that rank choices with the shared `sum`, which compensates for rounding.
- **Errors:** what a program can cause is a `CompileError`; a panic is a compiler bug. The interpreter runs only the compiler's IR, so it may panic; the emulator runs any text, so what it can't run is a `mist_vm::Fault`. `unsafe` code is forbidden.
- **Numbers:** a literal must read back in the game as the same double: write it with `numbers::spell`, never with `format!`.
- `research/` holds notes and experiments. `research/mindcode-bench/run.py` calls `mist-bench`.

## Commits

Conventional commits with a scope, such as `feat(units): …`, `fix(examples): …` or `docs: …`. Describe what changed in the language or compiler, citing doc sections.
