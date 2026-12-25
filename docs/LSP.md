# The language server

`mist lsp` serves the [Language Server
Protocol](https://microsoft.github.io/language-server-protocol/) on standard
input and output (DOCS §7.5). It answers from the compiler's own lexer, parser
and checker, so the editor reports what `mist` would.

## L1. Part of `mist`

Every `mist` has the server: there is nothing else to install. The crate
`mist-lsp` holds what the server knows, one module for each feature, without the
protocol's types. Only its `server` module speaks the protocol (`lsp-server`,
`lsp-types`).

## L2. Diagnostics

Each change sends the whole text, which is parsed and checked again. The
diagnostics are the checker's errors (SEMANTICS.md S15), or the one syntax
error: the parser stops at the first. The code of each is the rule it is about,
such as `S17`, with a link to the docs. Errors that only compiling finds, such as
a program that doesn't fit in 1,000 lines, are not reported.

A module (GRAMMAR.md D28) is read from the editor if it is open there, or else from
the disk. The first error in one is reported at its import, with the file and the
place. When a file changes, the open ones that import it are checked again.

## L3. Positions

The compiler counts code points. The protocol's characters are converted from
and to the encoding agreed with the client, UTF-16 unless it asks otherwise.

## L4. Names

Hover, go to definition, find references, highlights, renaming and the outline
use what the checker resolved: variables, functions, methods, structs, fields, enums,
variants, constants, links and exposed and remote variables. When the text doesn't parse,
they answer nothing rather than from an older version.

Going to a definition in a module opens its file. References are those in the
file itself.

A generic function or struct is one name, whatever it is used with (SEMANTICS.md
S29), and is shown as it is declared. What stands in its body has the types of
its first instance, and none if nothing calls it.

## L5. Completion and signatures

Text being written seldom parses. The word at the cursor is replaced by a
placeholder, and `;`, `then {}`, `do {}` or the closing brackets are added
until it does, dropping what follows the cursor if need be. The checker then
gives the type before a `.` and the names in scope. `@` lists the constants and
properties, `::` the variants of an enum, the functions of a type and what a module exports. A method is
offered after the `.` of a value, and nowhere else.

The likeliest come first: names of the program before functions, types and
keywords; after `sensor(@`, the properties. Where nothing follows on the line, a
keyword such as `while` brings the rest of its construct, for a client that
takes snippets.

## L6. Renaming

A rename is applied to a copy of the text and checked. It is refused if the
errors change or a name would then stand for something else. Exposed and remote
variables can't be renamed, as other processors read them by name
(MINDUSTRY.md W6, W7), and neither can what is exported (GRAMMAR.md D28). Built-in names and `self` can't either. In `P { x }`, `x` is a field
and a variable (GRAMMAR.md D21): renaming one of them writes `P { x: new }` or
`P { new: x }`.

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
`mist_lsp::descriptions`; a test checks that none is missing.

## L8. Inlay hints

A `let` without a type shows the one it was given, and a `for` its variable's, as
does a closure's parameter.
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
where it names one, as in `sensor(@health)`, and else a `variable`. The label of a
loop has no token, as the protocol has no kind for it.

As with other names (L4), there are neither hints nor tokens while the text
doesn't parse.

## L10. Enter

Enter at the end of a line completes the line, for a client that formats while
typing (`textDocument/onTypeFormatting`). A statement gets its `;`. A header
gets its block, with the cursor inside: `if ready` becomes
`if ready then { … }`, `while` and `for` get `do { … }`, and `func`, `struct`,
`enum`, `match`, `repeat`, `else` and `unsafe` get `{ … }`.

The parser says what is missing. Only an error right after the line's last
token counts, so a line that ends inside brackets or after an operator is left
alone. An expression right before a `}` is the block's value (GRAMMAR.md D5), so
it gets its `;` only once another statement follows it. An expression that goes
on with an operator on the next line must have that line already, or it is taken
to be finished.

## Not provided

Formatting a whole file (printing the syntax tree would drop comments) and incremental
synchronization.

## Summary

| Decision | |
|---|---|
| L1 | `mist lsp` is part of every `mist`; only `server` knows the protocol |
| L2 | The checker's errors, or the first syntax error |
| L3 | Positions in the client's encoding |
| L4 | Names as the checker resolves them |
| L5 | Completion patches unfinished text until it parses |
| L6 | A rename that would change the meaning is refused |
| L7 | Descriptions: the `//` comment at a declaration, or the built-in's own |
| L8 | Hints for types left out and for parameters' names, where they add something |
| L9 | Semantic tokens for names only, as the checker resolves them |
| L10 | Enter adds the `;` or the block that the parser says is missing |
