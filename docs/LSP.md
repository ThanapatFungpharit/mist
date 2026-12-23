# The language server

`mist lsp` (and `mist-dev lsp`) serves the [Language Server
Protocol](https://microsoft.github.io/language-server-protocol/) on standard
input and output (DOCS §7.5). It answers from the compiler's own lexer, parser
and checker, so the editor reports what `mist` would.

## L1. An optional extra

The server needs [pygls](https://pygls.readthedocs.io), which is installed by
the `lsps` extra, `mist[lsps]`. Mist without it has no dependencies; `mist lsp`
then says what to install. Only `mist.lsp.server` imports pygls, and `setup.py`
leaves that module as Python. `mist.lsp.features` holds what the server knows,
with no dependencies.

`mist lsp` never rebuilds an outdated install (`mist/update.py`): an editor
wouldn't wait minutes for its server. A rebuild that another run starts keeps
the extra.

## L2. Diagnostics

Each change sends the whole text, which is parsed and checked again. The
diagnostics are the checker's errors (SEMANTICS.md S15), or the one syntax
error: the parser stops at the first. Errors that only compiling finds, such as
a program that doesn't fit in 1,000 lines, are not reported.

## L3. Positions

The compiler counts code points. The protocol's characters are converted from
and to the encoding agreed with the client, UTF-16 unless it asks otherwise.

## L4. Names

Hover, go to definition, find references, highlights, renaming and the outline
use what the checker resolved: variables, functions, structs, fields, enums,
variants, links and exported and remote variables. When the text doesn't parse,
they answer nothing rather than from an older version.

## L5. Completion and signatures

Text being written seldom parses. The word at the cursor is replaced by a
placeholder, and `;`, `then {}`, `do {}` or the closing brackets are added
until it does, dropping what follows the cursor if need be. The checker then
gives the type before a `.` and the names in scope. `@` lists the constants and
properties, `::` the variants of an enum.

The likeliest come first: names of the program before functions, types and
keywords; after `sensor(@`, the properties. Where nothing follows on the line, a
keyword such as `while` brings the rest of its construct, for a client that
takes snippets.

## L6. Renaming

A rename is applied to a copy of the text and checked. It is refused if the
errors change or a name would then stand for something else. Exported and remote
variables can't be renamed, as other processors read them by name
(MINDUSTRY.md W6, W7). Built-in names can't either.

## L7. Descriptions

Hover, completion and signature help say what a name is for. Hover shows its
declaration, with each parameter, field and variant on a line of its own when
there are several, then the description.

A name the program declares is described by the `//` comment on the lines right
above its declaration, or else at the end of its line:

```mist
// A position on the map.
struct Position {
    x: number, // in tiles
    y: number, // in tiles
}
```

An empty line between a comment and a declaration parts them, so a file's header
describes nothing. A comment above a `for` or a `ubind` is about the block, not
its variable. Built-in names have descriptions of their own, in
`mist.lsp.descriptions`; a test checks that none is missing.

## L8. Inlay hints

A `let` without a type shows the one it was given, and a `for` its variable's.
A `let` whose value names its type, a struct literal or an enum's variant,
shows nothing, nor does a type that has an error in it.

A call shows its parameters' names before its arguments, for the program's own
functions and for the game's operations (MINDUSTRY.md). It leaves out:

- the built-in mathematics, such as `min(1, 2)`, and `print`;
- an argument that ends with the parameter's name, as `x`, `&mut x`, `p.x` and
  `b.sensor(@x)` do for `x`;
- the only argument of a call, unless it is a number, a `bool` or `null`:
  `wait(0.5)` shows `seconds:`, `u.locate_ore(@copper)` nothing.

## L9. Semantic tokens

Names are told apart by what the checker resolved, where a grammar sees only
identifiers: variables, parameters, fields, functions, methods, structs, enums,
variants and types. Keywords, literals, comments and operators are left to the
editor's grammar. The modifiers are `declaration`, `readonly` for what can't be
assigned, and `defaultLibrary` for built-in names. A `@` name is a `property`
where it names one, as in `sensor(@health)`, and else a `variable`.

As with other names (L4), there are neither hints nor tokens while the text
doesn't parse.

## Not provided

Formatting (printing the syntax tree would drop comments) and incremental
synchronization.

## Summary

| Decision | |
|---|---|
| L1 | `mist[lsps]` adds `mist lsp`; Mist alone has no dependencies |
| L2 | The checker's errors, or the first syntax error |
| L3 | Positions in the client's encoding |
| L4 | Names as the checker resolves them |
| L5 | Completion patches unfinished text until it parses |
| L6 | A rename that would change the meaning is refused |
| L7 | Descriptions: the `//` comment at a declaration, or the built-in's own |
| L8 | Hints for types left out and for parameters' names, where they add something |
| L9 | Semantic tokens for names only, as the checker resolves them |
