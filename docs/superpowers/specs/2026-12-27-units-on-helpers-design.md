# Units on helper processors: design

Date: 2026-12-27. Status: approved in conversation.

## Intent

A program that controls units and is too large for one processor should fit on two, with nothing but `processors { hyper: 2 }`. Today only functions that calculate can move to a helper, so a program that is mostly unit code gains nothing: one with 1,860 instructions still has 1,860 when all five functions that may move have moved.

## Goals

1. A function that senses or controls the unit it is given can run on a helper.
2. Its actions happen in the order they have on one processor.
3. Programs that compile today give the same MLOG.
4. Finding a placement for such a program doesn't take minutes.

## Not goals

- Speed. The main processor waits while the helper acts, so this makes programs fit, not run faster.
- Independent parts that run at once: step 5 of the decentralized processors design.
- Moving functions that print, draw, take arrays, use linked blocks or memory, `wait`, or bind a unit themselves.

What would make this a failure even if it works: a unit that gets its commands in another order, or a command that goes to another unit.

## What the game's source says

- `ubind` takes a unit as well as a type, and binds just that one (`LExecutor.UnitBindI`).
- `ucontrol`, `uradar` and `ulocate` need the unit bound to the processor that runs them. A unit under logic control goes over to whichever processor commands it next, and keeps its state (`checkLogicAI`).
- `sensor` reads any unit or building, linked or not (`SenseI`).

## Approaches

| Way | Trade-off |
|---|---|
| **Move functions that act on a unit (chosen)** | Works for any program and keeps the order; no faster, and each call copies its state both ways |
| Split each program by hand with `expose` and `remote` | No change to the compiler, but two files to keep in step, for every program |
| The whole program on both processors, half the units each | Faster per unit, but each still needs every instruction |

## Design

- **Which functions.** Those that take and give scalars, and through everything they call only calculate, sense units and buildings, read the clock that all processors share, and command the unit that they are given.
- **The call.** The protocol of CALLS.md C7. The helper binds the unit that it is given before it runs the function.
- **Order.** The main processor does nothing between starting such a call and its end, and the schedule moves nothing past it.
- **Who controls a unit.** `@controller` is the processor that commanded a unit last, so where a program reads it, functions that command a unit stay. Found in review.
- **When.** Only where the program doesn't fit with every calculating function moved. Largest first, as today. One that doesn't fit its helper goes back, and smaller ones are tried.
- **Compile time.** Once such a function has moved, a program that is too large at the smallest speed level isn't compiled at the others. Before that, only one that is far too large at every level is skipped, so programs that fit stay as they are.
