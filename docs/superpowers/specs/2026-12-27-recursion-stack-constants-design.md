# Recursion, the stack and compile-time evaluation: design

Date: 2026-12-27. Status: approved in conversation, to be built in three commits.

## Intent

Recursive programs should run fewer instructions, and what follows from constants alone should not run at all. Measured with `--stack bank1`:

| Program | Now | Possible |
|---|---:|---:|
| `fib(15)`, a constant argument | 23,630 | 1 |
| Primes below 1,000, in an array | 23,146 | 1 |
| Factorial of 12, from a run-time value | 155 | 64, as two loops |
| `fib(15)`, from a run-time value | 25,647 | 21,703, by undoing `n - 1`, before anything else |

(The last two "possible" numbers are MLOG written by hand, the last against the same shape written by hand.)

## Goals

1. **Constants.** A call or a loop that only computes on constants is run while compiling, recursion and arrays included.
2. **Recursion.** A step such as `n - 1` is undone after the call, not saved before it. A function that calls itself in one place becomes two loops where what it needs after the call can be recovered.
3. **Stack.** A saved value stays in its slot until it is needed. The stack pointer goes straight to the next slot used, and doesn't move when that is the slot it is at.

## Not goals

- Running totals (`n + sum(n - 1)` as one loop): they add in another order, which rounds differently.
- Remembering the results of calls at run time: it takes memory.
- New syntax or options.

It would be a failure if a program printed something else, ran more instructions than before, or no longer fit.

## What may differ

A recursion that fills the stack stops the program today. Run while compiling, or as loops, it finishes, as one that became a loop (C3) already does.

## Approaches

**Constants**

| Way | Trade-off |
|---|---|
| **Run regions of the IR, with calls and arrays** (chosen) | One evaluator, with MLOG's arithmetic (O4). Replaces the one for loops (O24) |
| Run the syntax tree (S21) | Exists, but sees only what the source writes as constant, before inlining and folding |
| Memoize or specialize functions | Helps calls with some constants, and grows the program |

**Recursion**

| Way | Trade-off |
|---|---|
| **Undo exact steps, and two loops** (chosen) | Same order of operations, same rounding. Needs the parameter to be a whole number |
| Accumulators | Fewer instructions, other rounding |
| Inline the function into itself | Tail duplication does this already where lines are free |

**Stack**

| Way | Trade-off |
|---|---|
| **A frame with a slot for each value, and a pointer followed while compiling** (chosen) | Saves pushes, pops and moves. Changes how calls, returns and the interpreter use the stack |
| Rewrite pushes and pops on the MLOG lines | Smaller change, but the lines no longer say which value is which |
| Two memory blocks | One pointer for two values, but another option and another block |

## Rules

**Constants (O24, widened).** A region starts at one point and runs along the one way that constants decide. It is replaced when it ran a loop or a call, by what is left of it: the world operations it passed, in order, then a store for each element it wrote that is still read. It ends before a branch that isn't settled, an operation without an exact result, an element whose value isn't known, an index out of range, and a call that does more than compute. A call takes at most 1,000,000 instructions, a loop 100,000. The stores left are at most the instructions of the region, and the room that the speed level has, up to 512; or the array is constant from there on.

**Undoing (C10).** For a function that only calls itself. A parameter that every call passes as `p + c` keeps its variable, and `p` comes back as `p - c`. Every call, from outside and from the function itself, must pass a whole number near enough to 0, or a step from another whole parameter. Chosen where it runs fewer instructions than saving.

**Two loops (C11).** For a function with one call of itself that isn't a tail call. Every value used after the call must be a parameter passed on unchanged or as `p + c`, or be computed from those by a few operations. The first loop goes down to the base case, the second does what follows each call, until the parameter is again what it was given. With no value needed after the call, a counter takes the parameter's place, and nothing need be whole. A recursion that never ends then runs forever, as with a tail call, where it stopped on a full stack.

**Frames (C12).** Each saved value has a slot of its activation. It is written once, before the first call that it outlives, and read back after a call only if it is used before the next one. The return address follows the same rule.

## Left to the builder

Names, module boundaries, slot order, and which tests keep covering run-time recursion once constants fold.
