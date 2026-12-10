# Mist

Mist is a small statically typed language that compiles to [Mindustry Logic (MLOG)](https://mindustrygame.github.io/wiki/logic/). The compiler aims to run the fewest MLOG instructions within the game's 1,000-line limit.

```sh
uv run mist examples/8_primes.mist   # compile to MLOG on stdout
uv run uvs check                     # lint, format, types and the full test suite
```

## Where to look

- [DOCS.md](docs/DOCS.md): the language and compiler specification, the source of truth.
- [GRAMMAR.md](docs/GRAMMAR.md), [SEMANTICS.md](docs/SEMANTICS.md), [IR.md](docs/IR.md), [OPTIMIZE.md](docs/OPTIMIZE.md), [STORAGE.md](docs/STORAGE.md), [CALLS.md](docs/CALLS.md), [CODEGEN.md](docs/CODEGEN.md), [MINDUSTRY.md](docs/MINDUSTRY.md): the detailed specs, with numbered decisions. [DECISIONS.md](docs/DECISIONS.md) covers open design questions.
- [examples/](examples/): sample programs.
- [TODO.md](docs/TODO.md): progress.
- [CLAUDE.md](CLAUDE.md): contributor notes (pipeline, conventions, pitfalls).
- [research/OPTIMIZER-RESEARCH.md](research/OPTIMIZER-RESEARCH.md), [research/MINDCODE-TECHNIQUES.md](research/MINDCODE-TECHNIQUES.md), [research/ARRAY-GAP.md](research/ARRAY-GAP.md): research notes comparing Mist with Mindcode. They expect a Mindcode checkout in `mindcode/`, which git ignores.
