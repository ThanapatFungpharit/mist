# Troubleshooting

Errors that people meet often, and programs that compile but don't work. For any other error, compile with `--docs`: under each, it names the rule that `mist explain` prints.

## The program doesn't compile

### Syntax

Syntax errors are reported together, one for a line, up to a bracket or a brace that is missing or one too many: correct that first. Names and types are checked once there are none.

| Error | Usual cause |
|---|---|
| `expected ';' after the statement` | A missing `;`. It is reported at the next word, which may be on the next line |
| `a variable is declared with 'let' …`, `Mist has no 'elif'` | Words of other languages: write `let mut x = 1;` and `else if` |
| `Mist has no 'switch'`, `'do'`, `'use'` or `'pub'` | Words of other languages: write `match`, `repeat { … } until c`, `import` and `export` |
| `Mist has no '? :'`, `'?'` or `'println!'` | Words of other languages: write `if c { a } else { b }`, `let Some(x) = o else { … };` and `print(…)` |
| `the type of an array is 'Array<T, N>'` | `[number; 3]` or `number[]`: write `Array<number, 3>` |
| `expected '{' after the 'if' condition, found '='` | `if a = 1`: write `if a == 1` |
| `a variant in a pattern needs its enum` | `Circle(r) => …`: write `Shape::Circle(r) => …`. Only `Some`, `None`, `Ok` and `Err` need none |
| `a comment starts with '//', not '#'` | A comment of another language |
| `an assignment has no value to assign` | `a = b = 0;`: write `b = 0; a = b;` |
| `Mist has no 'inline'` | Older programs had it: leave it out |
| `the type of a result follows '->', not ':'` | `func f(): number`: write `func f() -> number` |
| `nothing can follow the value of an 'if let' …` | `if let Some(x) = o and x > 1`: put a second `if` in the block |
| `'not' takes in all of a comparison` | `a == not b`: write `a == (not b)` or `a == !b` |
| `'//' starts a comment` | `7 // 2`: write `div_floor(7, 2)`. It is a warning where the program compiles without the `2` |
| `this statement ends at its '}'` | `if a { 1 } else { 2 } + 1` at the start of a statement: write `(if a { 1 } else { 2 }) + 1` |
| `type arguments in an expression need '::'` | `largest<number>(1, 2)`: write `largest::<number>(1, 2)` |
| `a method called with '.' takes no type arguments` | `s.f<number>(1)`: write `s.f(1)` where they follow from the call, or else `S::f::<number>(&s, 1)` |
| `expected '{' after the 'if' condition` | A block without braces, `if ready print(1);`: write `if ready { print(1); }`. The same for `while` and `for` |
| `a struct literal before a block needs parentheses around it` | `if P { x: 1 }.is_ok() {`: write `if (P { x: 1 }).is_ok() {` |
| `Mist has no '&&': use 'and'` | Also `or` for `\|\|`, and `+= 1` for `++` |
| `comparison operators cannot be chained` | `0 < x < 9`: write `0 < x and x < 9` |
| `'struct' starts a declaration, which goes outside of functions and blocks` | Types, constants and links go at the top level. A function may also go in another |

### Names and types

| Error | Usual cause |
|---|---|
| `unknown name 'x'; a function doesn't see the program's variables` | Pass `x`, or `&mut x` if the function changes it, or make it a `const` |
| `'Idle' is a variant of 'State'` | Write `State::Idle`, also in a `match` |
| `'b' is a whole element, and 'a' its index` | `for a, b in pairs`: write `for (a, b) in pairs` to take each apart |
| `only a 'loop' has a value` | `break n;` in a `while`, a `repeat` or a `for`: keep the value in a variable declared before the loop |
| `unknown name 'x', and no loop around this has that label` | `break x;` in a `loop` leaves the loop called `x` or gives it the value `x`: one of them is misspelled |
| `'x' is a label and a variable` | Give the label another name, or write `break (x);` for the value |
| `this pattern doesn't match every value …: name the value` | `for Some(x) in items`: write `for item in items`, and `if let Some(x) = item` in the loop |
| `unknown constant '@links-1'` | `-` is a part of names after `@`: write `@links - 1` |
| `unknown constant '@coper'` | A misspelled name of the game |
| `a condition must be a bool, found a number` | Write what you test: `count > 0` |
| `'+' needs numbers, found a str` | Text can't be joined: `print` the parts one after another |
| `an 'if' without 'else' must have type (), found a number` | The `if` is used as a value and needs an `else`, or the last expression in it needs a `;` |
| `function 'f' must return a number on every path` | A `;` after the last expression, or a way through without `return` |
| `'==' only compares, and nothing uses the result` | A warning about `x == 2;`: write `x = 2;` |
| `'x' may have no value here: a 'continue' can skip its 'let'` | `repeat { if … { continue; } let x = …; } until x > 5;`: declare `x` before the `continue` |
| `cannot infer a type from 'null'` | Write the type: `let mut u: Unit = null;` |
| `this call isn't constant: what the function does at 3:5 needs the program to run` | A `const` calls a function that prints or reads the game: leave that out, or use a `let` |
| `an array length must be known when the program is compiled` | Use a `const`, or a `Vec` with the most that you need |

### Ownership

| Error | Usual cause |
|---|---|
| `a reference can only be dereferenced or passed to a call` | `n == 1` or `match self` where `n` and `self` are references: write `*n` and `*self`. For a struct or an array, `copy(p)` |
| `cannot assign to immutable variable 'x'` | Declare it with `let mut` |
| `'a' is used after it was moved` | A struct or an array was passed by value: lend it with `&a`, or pass `copy(&a)` |
| `expected a &T; pass a borrow such as '&x'` | A `&` is missing in the call |
| `cannot assign to 'a' … while a 'for' loop iterates over it` | Loop over indices: `for i in 0..a.len` |
| `'x' is mutably borrowed twice in one call` | Two `&mut` to the same value, or to `a[i]` and `a[j]`, which may be the same |

[Ownership](ownership.md) explains these rules.

### The game

| Error | Usual cause |
|---|---|
| `a Building has no method …; it is now …` | The MLOG name: Mist has its own, such as `print_flush` |
| `'stop' controls a unit, and 'u' is the bound unit here` | A unit can only be commanded by the name that `ubind … as` gives it |
| `'ubind' blocks can't be nested` | A processor binds one unit at a time: put the second block after the first |
| `'@health' is a property: it can only be sensed` | Properties can't be kept in variables: write `sensor(@health)` where you need it |
| `'d.print' takes the text that it shows` | Older programs printed it first: write `d.print(x, y, text, align)` |
| `this search replaces what the loop around it goes over` | A processor keeps one list of what it found: search before the loop, or go over `units_of(team)` |
| `only a world processor has 'explode'` | The program needs `processors { main: world }`, and a world processor to run on |
| `processors are a declaration, not an attribute` | `#[parallel(…)]` and `#[world]` of older programs: write the line that the error shows |

### The size

| Error | What to do |
|---|---|
| `the program needs … instructions, more than the 1000 a processor holds` | [When a program doesn't fit](performance.md#when-a-program-doesnt-fit) |
| `no storage fits array 'a'`, or it `doesn't fit the content categories left` | Link a [memory block](performance.md#memory-blocks) and name it with `--memory` |

## The program does nothing

1. **Are the names right?** Compare each `link` with the names that the game shows on the linked blocks. MLOG says nothing about names it doesn't know. A core shard is `shard1`, not `core1`.
2. **Is everything linked and in range?** A processor controls linked blocks only.
3. **Did it stop?** An array index out of range, a full `Vec` or `Map` or too deep a recursion stops the program for good. Open the processor's **Variables** and look at `@counter`: if it never changes, the program stopped or waits there. Editing the code starts it again.
4. **Does it reach `print_flush()`?** Text shows only then.
5. **Is it the right kind of processor?** A program with `processors { main: world }` needs a world processor.
6. **Is it the right version of the game?** See [Game versions](performance.md#game-versions).

## The program does something odd

| What you see | Likely cause |
|---|---|
| A counter always shows the same | The program starts over after each pass, and `let` with it: see [A program runs again and again](getting-started.md#a-program-runs-again-and-again) |
| `null` in the text | Something isn't there: a unit, a link, a remote variable with another name. Or a division by 0 |
| Text is cut off | More than 400 characters before a flush |
| A drawing is incomplete | More than 256 draw commands before a flush |
| A drawing or a message shows another text as well | That was printed before it and not flushed: flush it first. The compiler warns about it |
| `sin` and `cos` are wrong | Angles are in degrees |
| A number such as `0.1 + 0.2` prints as `0.30000000000000004` | Numbers are binary fractions: round before printing, `floor(x * 100) / 100` |
| Only one unit of many moves | Each pass binds the next unit: let the program run, or use a loop |
| Units go back to their old work | No command for 10 seconds. Command them in every pass |
| Changes to a shared variable are lost | Two programs write the same variable: let each variable have one writer |

## Something else

A crash of `mist` itself, or MLOG that doesn't do what the program says, is a bug in the compiler. Please [report it](https://github.com/ThanapatFungpharit/mist/issues), with the program and the command.
