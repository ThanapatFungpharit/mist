# Contributing to Mist

Bug reports, fixes, documentation and ideas are welcome. For a larger change, such as new syntax, please open an [issue](https://github.com/ThanapatFungpharit/mist/issues) first.

## Report a bug

Include the program, as small as you can make it, the command, what `mist --version` prints, and what you expected. If the MLOG does the wrong thing, say in which version of the game. A crash of `mist` is always a bug.

## Set up

You need [Rust](https://rustup.rs/) 1.96 or later. There is nothing else to install.

```sh
git clone https://github.com/ThanapatFungpharit/mist.git && cd mist
cargo run --release -p mist-cli -- examples/08_primes.mist   # compile a program with your changes
```

## Find your way

[docs/DOCS.md §7](docs/DOCS.md#7-compiler-architecture) shows the crates and the stages of the compiler, with the module and the document of each. Some common changes:

| To change | Look at |
|---|---|
| Syntax | `crates/mist/src/syntax`, [GRAMMAR.md](docs/GRAMMAR.md) |
| A type rule or an error | `crates/mist/src/semantics/checker`, [SEMANTICS.md](docs/SEMANTICS.md) |
| An operation of the game | `semantics/catalog.rs` for its types, `codegen/operations.rs` for its MLOG, `crates/mist-lsp/src/descriptions.rs` for its description, [MINDUSTRY.md](docs/MINDUSTRY.md) |
| An item, block or variable of the game | `semantics/constants.txt`, `crates/mist/content` |
| An optimization | `crates/mist/src/opt` for the IR, `codegen/post` for MLOG |
| The library (`Vec`) | `crates/mist/src/syntax/vec.mist` |

The modules of `mist` depend on each other in one direction only: `source`, `numbers`, `docs`, `syntax`, `mlog`, `semantics`, `ir`, `analysis`, `opt`, `storage` and `calls`, `codegen`, `driver`.

## Check your change

All of these must pass, and run on every pull request:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
```

The whole suite takes a minute or two. To run a part of it, name a module or a part of a test's name:

```sh
cargo test -p mist --test suite checker::
```

### Tests

`crates/mist/tests/suite` has a module for each subject. For most changes to the compiler, add a program to the module that fits.

- **Many tests compare** the reference interpreter with the emulated MLOG. Both run what `ir::lower` made, so a mistake in lowering passes them. For a change to what a program means, write a test with the literal output that you expect.
- **Tests of errors** list every error that a program gives, exactly. One mistake should give one error.
- **Golden files** in `crates/mist/tests/golden` hold the MLOG of every program in the repository. If yours changes it on purpose, write them again and read the diff:

  ```sh
  MIST_GOLDEN=update cargo test -p mist --test suite golden
  ```

### Speed

The compiler has one goal: programs that run fewer instructions ([DOCS.md §8.1](docs/DOCS.md#81-optimization-objective-maximum-speed)). For a change to the optimizer, measure all examples and benchmarks before you start, and compare afterwards:

```sh
cargo run --release -p mist-bench -- bench --json /tmp/before.json      # on `main`
cargo run --release -p mist-bench -- bench --compare /tmp/before.json   # with your change
```

An optimization must be general, never made for one program. It must not change what a program prints, does or in which order.

`mist-bench` can also run a single program:

| Command | |
|---|---|
| `mist-bench run FILE` | Compile and run a program: steps and output, as JSON |
| `mist-bench emulate FILE` | Run MLOG |
| `mist-bench bench [filter]` | Instructions that the examples and benchmarks run |
| `mist-bench estimate` | How well the estimate of how often lines run fits (CODEGEN.md G11) |
| `mist-bench mlog DIR` | Compile every program into a folder |

The emulator doesn't simulate the world: a sensor gives a fixed stand-in ([MINDUSTRY.md §5.1](docs/MINDUSTRY.md#51-checking-it)).

## Documentation

A change to what Mist does updates the documents in the same pull request:

- **The reference and the documents about the compiler** (`docs/*.md`) say what is, not what should be. Rules have names, such as `S17`, which errors and comments cite, so names and section numbers must keep their meaning. A new rule takes the next free number, and a line in the summary at the end of the document. `mist explain` prints the text from these files.
- **The guide** (`docs/guide`) teaches. Keep it short, and link to the reference for the details.
- **The changelog** gets a line for what users notice.

The tests check much of it, in `crates/mist/tests/suite/guide.rs`:

- Every `mist` code block in the guide and in the README is a whole program that compiles. In the reference, it must parse.
- A block right after it with the language `output`, `errors` or `mlog` must be exactly what the program prints, the errors that it gives, or its MLOG.
- Links lead to a file and a heading that exist, and the index lists every page.
- The reference names every operation, property and built-in type.

An optimization may change the MLOG that the README shows. Then the test prints the new one.

## Code

- `unsafe` code is forbidden. What a program can cause is a `CompileError`; a panic means a bug in the compiler.
- The output must be the same on every run. Iterate over an `IndexMap` or sorted ids, never over a hash table, and break ties.
- Write numbers in MLOG with `numbers::spell`, so that the game reads the same number back.
- [CLAUDE.md](CLAUDE.md) has more conventions and pitfalls. It is written for coding agents, and useful to people.

## Commits

Use [conventional commits](https://www.conventionalcommits.org/) with a scope, such as `feat(units): …`, `fix(examples): …` or `docs: …`. Describe what changed in the language or the compiler, and cite the rule: `fix(checker): report a moved field once (SEMANTICS.md S15)`.

By contributing, you agree that your work is under the [MIT license](LICENSE) of the project.
