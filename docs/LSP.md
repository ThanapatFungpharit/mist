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
diagnostics are the checker's errors (SEMANTICS.md S15), or its syntax
errors. The code of each is the rule it is about,
such as `S17`, with a link to the docs. Errors that only compiling finds follow
(L13). What is allowed but hardly meant is a warning, in the file that has it: `7 // 2`
before a line that goes on (GRAMMAR.md D9), or `n == 2;` (SEMANTICS.md S55).

A module (GRAMMAR.md D28) is read from the editor if it is open there, or else from
the disk. The first error in one is reported at its import, with the file and the
place. When a file changes, the open ones that import it, or that couldn't, are
checked again.

The paths of imports start from the folder of the program, but a module that is open
doesn't say which that is. If an open file imports it, its paths start where that
file's do. Otherwise they start from the nearest folder around it that has all the files
it imports, or else most of them.

## L3. Positions

The compiler counts code points. The protocol's characters are converted from
and to the encoding agreed with the client, UTF-16 unless it asks otherwise.

## L4. Names

Hover, go to definition, find references, highlights, renaming and the outline
use what the checker resolved: variables, functions, methods, structs, fields, enums,
variants, constants, links and exposed and remote variables. When the text doesn't parse,
they answer from what is left of it (L11), never from an older version.

Going to a definition in a module opens its file. References are those in the
file itself.

A generic function or struct is one name, whatever it is used with (SEMANTICS.md
S29), and is shown as it is declared. What stands in its body has the types of
its first instance, and none if nothing calls it.

## L5. Completion and signatures

Text being written seldom parses. The word at the cursor is replaced by a
placeholder, and `;`, `{}` or the closing brackets are added
until it does. If it still doesn't, what else is wrong is taken out (L11), or what
follows the cursor is dropped. The checker then
gives the type before a `.` and the names in scope. `@` lists the constants and
properties, `::` the variants of an enum, the functions of a type and what a module exports. A method is
offered after the `.` of a value, and nowhere else.

The likeliest come first: names of the program before functions, types and
keywords; after `sensor(@`, the properties. Where nothing follows on the line, a
keyword such as `while` brings the rest of its construct, for a client that
takes snippets. `release` after `ubind u as v` and `step` after the range of a `for`
are offered in these places only, and nothing else is, as they are names elsewhere
(GRAMMAR.md D46).

What is offered on a value is what the file sees of its type (SEMANTICS.md S52): the
functions that a module adds only where it is imported. A function with several versions
is one entry, `move (+1 overload)`. Signature help lists them all, first the one that
the arguments so far fit. An operator isn't offered, as it has no name to call it by.

In an `import`, the path is completed one part at a time, from the disk and from the
folder that paths start from (L2): the modules there, its folders, and `..` at the
start. A `/` offers what is in the folder before it. Left out are the file itself and
names that an import can't write, such as `2d.mist`. After the path comes `as`.

## L6. Renaming

A rename is applied to a copy of the text and checked. It is refused if the
errors change or a name would then stand for something else, and while the text
doesn't parse, as neither can be told. Exposed and remote
variables can't be renamed, as other processors read them by name
(MINDUSTRY.md W6, W7), and neither can what is exported (GRAMMAR.md D28). Built-in names, `self` and operators can't either. The versions of a function
(SEMANTICS.md S52) have one name, and are renamed together. In `P { x }`, `x` is a field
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
`mist_lsp::descriptions`; a test checks that none is missing. Those whose use isn't
plain from their parameters have an example too, which hover and completion show
and signature help leaves out. A test compiles and runs each one.

A keyword shows its form and what it does, such as `ubind @poly as u { … }`, and so
does a word that is one only in its place, such as `loop` or `expose` (GRAMMAR.md
D46, D47), unless the program has something of that name.

## L8. Inlay hints

A `let` without a type shows the one it was given, and a `for` its variable's, as
does a closure's parameter and a name in a pattern.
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
loop has no token, as the protocol has no kind for it. `Self` is a `type`.

As with other names (L4), there are neither hints nor tokens for what doesn't
parse.

## L10. Enter

Enter at the end of a line completes the line, for a client that formats while
typing (`textDocument/onTypeFormatting`). A statement gets its `;`. A header
gets its block, with the cursor inside: `if ready` becomes
`if ready { … }`, and so for `while`, `for`, `func`, `struct`, `enum`, `match`,
`repeat`, `else` and `unsafe`.

The parser says what is missing. Only an error right after the line's last
token counts, so a line that ends inside brackets or after an operator is left
alone. An expression right before a `}` is the block's value (GRAMMAR.md D5), so
it gets its `;` only once another statement follows it. An expression that goes
on with an operator on the next line must have that line already, or it is taken
to be finished.

## L11. Text that doesn't parse

The parser stops at an error, and text being written seldom parses. So that
the rest of a file keeps its names, colors and hints meanwhile, what is wrong is
taken out, and what is left is checked:

- A missing `;`, or a `{` or `}` where the braces show that one is missing, takes
  the place of the space after the token before it. Brackets still open at the end
  are closed there.
- Or else the statement, field or arm around the error becomes spaces. It ends
  before a line that starts with a keyword such as `let` or `func`. If it is the
  header of a block, the block stays.
- A string or a comment that isn't closed ends with its line.

The compiler finds the syntax errors after the first in the same way (`syntax::recovery`,
SEMANTICS.md S15).

This is repeated until the text parses, up to 40 times. What is left stays where it
is, so its offsets are those of the text. Only names are taken from it: its errors
aren't reported, as a name whose declaration was taken out is unknown there.

## L12. Quick fixes

An error may come with edits that solve it (`textDocument/codeAction`):

- the token that the parser misses, but for braces, as where they go can't be told;
- Mist's word for one of another language, such as `func` for `fn` or `and` for `&&`;
- `mut` where a variable is declared, for one that is assigned or borrowed `&mut`;
- `&`, `&mut` or `copy(&…)` around an argument;
- names close to an unknown one, of those that completion offers there (L5), or
  the one that the game's older name stands for now;
- the fields that a struct literal misses, with `0`, `false` or `null`, and the arms
  that a `match` misses, with `{}`;
- an `import`, if there is such a module, also the library's (SEMANTICS.md S54) that has
  the function which a type lacks;
- `overload` before a function that a type has already;
- `=` for the `==` of a statement that only compares (SEMANTICS.md S55), and nothing
  for an `inline` (GRAMMAR.md D7).

As a rename is (L6), each is applied to a copy of the text and checked. It is offered
only if the error is gone and no other is in its place, but for a name that is known
then and used wrongly, or if the parser gets further. At most three are offered for
an error, and one that is alone is the preferred one.

## L13. Errors that only compiling finds

A program may have no errors and still not compile: it needs more than 1,000
instructions, or an array finds no storage. Once a text without errors stays as it is
for 0.4 seconds, a thread of its own compiles it, as that can take seconds. The error
shows on the first line that isn't a comment. It stays while the text changes, until
the next is compiled, and gives way to the checker's.

The smallest program is tried first (DOCS §8.1). Only if that fails are the speed
levels, of which one may be smaller.

The server compiles as `mist` does without options. Memory blocks for arrays and for
the stack are given in the client's `initializationOptions`:

```json
{ "memory": ["cell1", "bank1"], "stack": "cell2" }
```

## Not provided

Formatting a whole file (printing the syntax tree would drop comments) and incremental
synchronization.

## Summary

| Decision | |
|---|---|
| L1 | `mist lsp` is part of every `mist`; only `server` knows the protocol |
| L2 | The checker's errors, or the syntax errors |
| L3 | Positions in the client's encoding |
| L4 | Names as the checker resolves them |
| L5 | Completion patches unfinished text until it parses; the path of an `import` is completed from the disk |
| L6 | A rename that would change the meaning is refused |
| L7 | Descriptions: the `//` comment at a declaration, or the built-in's own |
| L8 | Hints for types left out and for parameters' names, where they add something |
| L9 | Semantic tokens for names only, as the checker resolves them |
| L10 | Enter adds the `;` or the block that the parser says is missing |
| L11 | A syntax error takes its own statement with it, not the names of the rest |
| L12 | Quick fixes, offered only if applying one solves the error |
| L13 | A thread compiles texts without errors, to report what only that finds |
