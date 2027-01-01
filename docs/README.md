# Mist documentation

New to Mist? Read [Getting started](guide/getting-started.md), then the tutorial in order. Each page stands on its own if you only need one subject.

## Guide

### The language

1. [Getting started](guide/getting-started.md): install, a first program, into the game
2. [Language basics](guide/language-basics.md): values, variables, operators, text, `null`
3. [Control flow](guide/control-flow.md): `if`, loops, `match`
4. [Functions](guide/functions.md): defaults, tuples, closures, recursion
5. [Structs and enums](guide/structs-and-enums.md): your own types, methods and operators
6. [Arrays and lists](guide/arrays-and-lists.md): `Array`, `Vec`, `Map`, indices
7. [Ownership](guide/ownership.md): moving, copying, `&` and `&mut`
8. [Generics and modules](guide/generics-and-modules.md): reusing code, versions of a function
9. [The standard library](guide/library.md): what comes with Mist, `Vector2`

### The game

10. [Blocks and sensors](guide/blocks-and-sensors.md): links, reading and control, turrets, memory
11. [Units](guide/units.md): `ubind`, commands, finding things
12. [Displays and text](guide/displays-and-text.md): message blocks, drawing, colors
13. [Several processors](guide/several-processors.md): `expose`, `remote`, `processors`
14. [World processors](guide/world-processors.md): scripting maps

### Help

- [Recipes](guide/recipes.md): short programs for common jobs
- [Performance and limits](guide/performance.md)
- [Troubleshooting](guide/troubleshooting.md)
- [The `mist` command](guide/command-line.md)
- [Editors](guide/editors.md)
- [Examples](../examples/README.md)

## Reference

These specify the language exactly, with the reasons. Each rule has a name, such as `S17` or `W5`, which errors and the source code cite. `mist explain S17` prints one.

| | Rules | |
|---|---|---|
| [Grammar](GRAMMAR.md) | `D` | What can be written: tokens, precedence, every construct |
| [Semantics](SEMANTICS.md) | `S` | What it means: types, scopes, ownership, borrowing, built-in functions, `Vec`, `Map` |
| [Mindustry](MINDUSTRY.md) | `W` | Every operation, property and constant of the game |

## Inside the compiler

Start with [Design and architecture](DOCS.md): what the target can do, how a program is compiled, and what is optimized. Then, by stage:

| | Rules | |
|---|---|---|
| [IR](IR.md) | `I` | The intermediate representation, and lowering to it |
| [Optimization](OPTIMIZE.md) | `O` | Passes over the IR |
| [Calls](CALLS.md) | `C` | Inlining, calling conventions, the stack, helper processors |
| [Storage](STORAGE.md) | `M` | Where arrays live, and how that is chosen |
| [Code generation](CODEGEN.md) | `G` | Writing MLOG, and passes over it |
| [Language server](LSP.md) | `L` | `mist lsp` |
| [Decisions](DECISIONS.md) | `V` | Larger choices, and what a later version could change |
| [Open work](TODO.md) | | What isn't done yet |

[CONTRIBUTING.md](../CONTRIBUTING.md) covers building, testing and changing Mist, and [`research/`](../research/README.md) the experiments behind some of the choices.
