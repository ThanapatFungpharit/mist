# Mist

A compiler from Mist, a small statically typed language, to Mindustry Logic (MLOG). Python 3.14t (free-threaded), managed with `uv`, no runtime dependencies (but for the optional `lsps` extra: the language server). Independent work (speed levels, loop layouts, the tail-duplication beam) runs on threads through `mist.parallel`, which falls back to serial when the GIL is on; combine results in a fixed order so the output never depends on thread timing.

## Commands

```sh
uv run uvs check        # ruff check, ruff format --check, mypy (strict), pytest -n auto: all must pass
uv run uvs fix          # ruff --fix and ruff format on src/ and tests/
uv run uvs test         # pytest -n auto: the full suite in parallel; serial is very slow
uv run pytest tests/test_checker.py -k cascade   # one file or test
uv run pytest -n auto --shard 1/4   # one of 4 parts of the suite, as CI runs it
uv run mist-dev examples/08_primes.mist           # compile to MLOG on stdout, from the source as it is (see --help)
uv run uvs install      # install `mist`, compiled with mypyc (4-8 min): the source as it was then, so not for testing changes; it says when it is outdated (`mist/update.py`)
uv run uvs install-lsps # the same as `install`, with the `lsps` extra (`mist lsp`)
uv run uvs build        # the same as a wheel in dist/
```

`tests/test_codegen.py` and `tests/test_speed.py` dominate the run time. Use `-n auto` for them, and run the narrow test files first while iterating. In tests, take `generate` from `test_codegen`, not `mist.codegen`: it records each text's `restarts_at_zero`, so `emulated()` doesn't generate the program a second time.

## Pipeline

`mist.compiler.compile_program` runs, in order (DOCS §7.1):

1. `syntax/`: lexer, parser, AST (GRAMMAR.md)
2. `semantics/`: `checker.py` (types, places, borrows) and `flow.py` (initialization, moves) (SEMANTICS.md)
3. `ir/lower.py`: AST to SSA IR (IR.md). `ir/interp.py` is the **reference interpreter**
4. `opt/`: SCCP, GVN, LSE, DCE, loops, unrolling, peephole (OPTIMIZE.md)
5. `calls/`: inlining and call planning (CALLS.md)
6. `storage/`: where each array lives: variables, keyed, memory, packed, tables (STORAGE.md)
7. `codegen/`: `emit.py` to MLOG, `post.py` MLOG-level passes, `emulate.py` an MLOG emulator (CODEGEN.md)

`lsp/` is the language server (LSP.md): `features.py` answers from the lexer, parser and checker without dependencies, `server.py` speaks the protocol with pygls and isn't compiled.

`instructions/` models MLOG instructions and operands. `world.py` and MINDUSTRY.md describe the game world.

The compiler tries several speed levels (`SPEED_LEVELS`) and keeps the fastest program that fits the 1,000-instruction limit.

## The docs are the spec

- `docs/DOCS.md` is the source of truth. The other specs in `docs/` refine it, each with numbered decisions: GRAMMAR `D#`, SEMANTICS `S#`, IR `I#`, STORAGE `M#`, CALLS `C#`, CODEGEN `G#`, OPTIMIZE `O#`, LSP `L#`, MINDUSTRY `W#`, DECISIONS `V#`. Code cites them in docstrings and comments, as in `(SEMANTICS.md S19)`. Keep the citations accurate.
- A behavior change updates the matching doc and its summary table in the same change. TODO.md tracks progress.
- Every Mist example in DOCS.md and GRAMMAR.md must parse (`test_docs_syntax.py`), and the MLOG snippets in DOCS.md must build (`test_docs_examples.py`).

## Goals

- **Speed is the only optimization objective:** minimize the number of MLOG instructions *executed*. Code size is only the hard 1,000-line limit, so growing code is fine when it runs fewer instructions. Measure with `python bench/bench.py --json FILE` and `--compare FILE`.
- Optimizations must be general compiler changes. Never special-case a benchmark program or edit generated MLOG by hand (`research/mindcode-bench/run.py` compares against Mindcode).

## Conventions and pitfalls

- **Testing correctness:** `test_behavior.py` and `test_codegen.py` mostly check that optimized code, the reference interpreter and the emulator agree. They all share `ir/lower.py`, so a lowering bug passes them. For a semantics fix, add a test that asserts the literal printed output.
- **Checker diagnostics (S15):** report every error, but never a cascade. An expression that failed gets `ERROR`, which `is_lenient` accepts everywhere. Check leniency before reporting a mismatch. Tests assert the exact error list (`errors(source) == [...]`).
- **Side tables** produced by the checker and read by lowering are keyed by `id(node)`, never by the node itself: equal AST nodes compare equal.
- **References** are copy-in/copy-out (DOCS §7.3). A borrowed place is resolved at its argument but copied in after all arguments are evaluated. The borrow rules (SEMANTICS §7) are what make copying indistinguishable from aliasing; keep them that way.
- **Types:** mypy runs in strict mode with `allow_redefinition`, and the code has no `# type: ignore`: keep it that way. Narrow with `assert`/`isinstance`; a test that passes a wrong type on purpose says so with `cast(Any, …)`. Replace a method by subclassing, not by assigning to it. `post.py` compares instruction types with `type(i) in …` for speed; use its `_is_jump` helper so mypy can narrow.
- **mypyc:** a wheel or an install is compiled by default (`MIST_MYPYC=0` turns it off) and gives `mist`; the editable install of `uv run` is pure Python and gives `mist-dev`. `setup.py` compiles every module except `__main__`, `codegen/emulate.py` and `world.py` (tests and research subclass `Emulator` and `World`). The test suite targets pure Python: in the compiled wheel, monkeypatches of module functions don't reach compiled callers, and the nesting limit differs. CI builds the wheel and compares its MLOG byte for byte with pure Python's (`.github/workflows/test.yml`); to do it by hand, install the wheel in a scratch venv, run `bench/mlog.py DIR` with each Python and `diff -r` the two. Compiled code enforces annotations at run time, so: copy an instruction with its `copy()` and an IR node with `dataclasses.replace`, never `copy.copy`; don't compare tuples or numbers with `is`; don't swap two variables (`a, b = b, a`) after narrowing one, or catch two kinds of error under one name in a function; annotate a value that may be an int `Number` (`mist.numbers`), not `float`; take enums, not strings that convert to them (`check_keyword`).
- `uv run uvs check` runs ruff on `src/` and `tests/` but mypy on the whole project, including the scratch scripts in `research/` and `bench/`. mypy runs twice: `research/storage-choice/bench.py` shares the module name `bench` with `bench/bench.py`.

## Commits

Conventional commits with a scope, such as `feat(units): …`, `fix(examples): …` or `docs: …`. Describe what changed in the language or compiler, citing doc sections.
