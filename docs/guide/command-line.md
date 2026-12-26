# The `mist` command

```sh
mist program.mist                  # MLOG on standard output
mist program.mist -o program.mlog  # to a file
mist - < program.mist              # from standard input
```

Errors, warnings and reports go to standard error, so `mist program.mist | wl-copy` (or `xclip`, `pbcopy`, `clip`) copies just the MLOG. The exit code is 0 if the program compiled, 1 if it didn't, and 2 for a wrong command.

## Options you may need

| Option | |
|---|---|
| `-o`, `--output FILE` | Write the MLOG to a file. Programs for [helper processors](several-processors.md#one-program-on-several-processors) go beside it, as `FILE` with `.processor1` before its ending |
| `--memory BLOCK…` | Linked memory cells or banks that [arrays may use](performance.md#memory-blocks) |
| `--stack BLOCK` | A linked memory cell or bank for the stack of recursive functions |
| `--report` | Lines, estimated instructions, and where arrays went |
| `--docs` | Under each error, the rule that it is about |
| `--unsafe` | Test no array index at run time, as if everything were in an `unsafe` block |
| `--no-speed-trades` | Make a small program rather than the fastest |
| `-V`, `--version` | The version of `mist`: the compiler and the language server are one program |
| `--color auto`, `always` or `never` | Colors in errors. `auto` also follows `NO_COLOR` |

`--memory` takes all the words after it, so put the file first: `mist program.mist --memory cell1 bank1`.

## Options for comparing results

These change how the compiler chooses. The defaults are nearly always best.

| Option | |
|---|---|
| `--prefer-size` | Choose storage for arrays by size first |
| `--pack` | Pack arrays of `bool` into bits wherever possible, not only where it is estimated to be cheaper |
| `--tables full`, `hybrid` or `both` | Also consider jump tables for whole arrays ([STORAGE.md §5.7](../STORAGE.md)) |
| `--declare-first` | Put the lines that declare variables first, not after the program ([CODEGEN.md G7](../CODEGEN.md)) |
| `--declare-unreached` | The default, the opposite of the last |

## Other commands

| | |
|---|---|
| `mist explain S17` | Print a rule of the language, with a link |
| `mist explain SEMANTICS.md 3.5` | Print a section |
| `mist lsp` | Run the language server, for [editors](editors.md) |
| `mist help` | List the options |
