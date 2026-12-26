# Performance and limits

What makes a program fast, and what to do when it doesn't fit. Before: [World processors](world-processors.md). See also: [Troubleshooting](troubleshooting.md).

## What the compiler aims for

A processor runs a fixed number of instructions in each tick, of which there are 60 a second:

| Processor | Instructions a tick | A second | Range |
|---|---|---|---|
| Micro | 2 | 120 | 10 tiles |
| Logic | 8 | 480 | 22 tiles |
| Hyper | 25 | 1,500 | 42 tiles |

So Mist has one goal: **to run as few instructions as possible**. It spends lines freely for that, copying functions and unrolling loops, up to the 1,000 lines that a processor holds. A short program often becomes 900 lines of MLOG. That is intended: lines that aren't run cost nothing.

`--report` shows where the lines went, and an estimate of the instructions in one pass:

```sh
mist examples/02_reactor_safety.mist --report
```

```text
23 of 1000 instructions
  lines  executed  function (executed: estimated per run, G11)
     23      16.0  (entry)
```

## What costs

| | Instructions |
|---|---|
| An operator, a math function, one `sensor`, one command | 1 |
| `const`, structs, enums, tuples, methods, generics, closures, modules | 0 of their own |
| `if` | 1 or 2 |
| A function call that isn't copied into its caller | 2, and 1 for each argument and to return |
| An array element at an index known when compiling | 0 |
| An element at a run-time index | 1 to 4, and up to 2 to test the index |
| `sensor(@team)` as a value | 3; compared with a constant such as `@crux`, 1 |

Constant calculations cost nothing, and neither do whole loops over constants, which run while compiling.

## Writing fast programs

1. **Read each sensor once.** The compiler can't merge two `sensor` calls, as the world may change in between. Keep the value in a `let`.
2. **Do slow things less often.** A program that reacts to a reactor in every pass doesn't need to redraw its display each time.
3. **Leave loops early** with `break`, and test first what is most often false in an `and`.
4. **Don't optimize by hand** what the compiler does: copying functions, unrolling, replacing multiplication, reusing variables. Clear code is as fast.
5. **Use `unsafe` for hot array accesses** that you know are in range. [Arrays](arrays-and-lists.md#indices-are-checked) explains the risk.
6. **Use a faster processor,** or [several](several-processors.md#one-program-on-several-processors).

A program that waits doesn't need speed. `wait(1)` at the end of one that shows a report is good for the server.

## When a program doesn't fit

```text
error: the program needs 1560 instructions, more than the 1000 a processor holds
```

The compiler reports this only after it has tried its smallest version, without any copying for speed. So:

1. Look at the report under the error: which function has the most lines, and is it copied to many places by `inline`?
2. Replace repeated code by a loop or a function.
3. Print less text in separate pieces, and draw with loops over data.
4. Give arrays a memory block.
5. Split the work over [several processors](several-processors.md).

`--no-speed-trades` compiles the small version on purpose, for example to compare or to read the MLOG.

## Memory blocks

By default, arrays live in the processor's variables. A linked memory cell (64 values) or bank (512) holds bigger ones, and makes access to them cheaper:

```sh
mist inventory.mist --memory bank1
mist search.mist --memory cell1 bank1 --stack cell2
```

- The names must be those that the game shows for the links, and start with `cell` or `bank`.
- `--memory` lets the compiler use the blocks for arrays, where that is faster. `--stack` puts the stack of recursive functions in one.
- What is in them when the program starts is overwritten.

## Limits of the game

| | |
|---|---|
| Program | 1,000 lines |
| Text buffer, message block | 400 characters, 24 lines on the block |
| Draw buffer | 256 commands |
| Logic display, large logic display | 80 × 80, 176 × 176 pixels |
| Memory cell, bank | 64, 512 values |
| Whole numbers that are exact | up to 2⁵³ (9,007,199,254,740,992) |
| Units bound at a time | 1 for each processor |

A limit that isn't one: a processor can have as many variables as you like.

## Game versions

Programs are made for v8 of Mindustry, build 160 or later. Older versions aren't supported, and nothing in a program checks for them: it may do something wrong there without an error.
