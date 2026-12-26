# Open work

What isn't done yet. What is done is described by the documents of the [index](README.md) and listed in the [changelog](../CHANGELOG.md). [DECISIONS.md](DECISIONS.md) has ideas for the language, under *Later*.

## Optimizer

- **Constant loops that fill or read arrays**, run while compiling. Those on single values already are (OPTIMIZE.md O24).
- **The first laps of a loop peeled** while its values are constant, as in `for r in 0..@links` over work that only depends on `r`. Tail duplication does it only by luck (OPTIMIZE.md O21, CODEGEN.md G10).
- **A frequency estimate on the MLOG lines themselves**: branch probabilities carried through the line rewrites, so that they keep the flow, and a copy's fall-through known exactly. A first try chose slower programs and was too slow for the beam search (CODEGEN.md G11).

## Helper processors

- **Placement that splits one function's calls** between helpers, with a copy on each, and that runs a loop's laps on several helpers (CALLS.md C8).

## Tools

- **An extension for an editor**, with a grammar for highlighting. The language server exists ([LSP.md](LSP.md)).

## To confirm in the game

- The build whose content is in `content/v8.txt` still has to be named (STORAGE.md §8.1).
