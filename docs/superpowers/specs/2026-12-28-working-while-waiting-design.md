# Working while helpers run: design

Date: 2026-12-28. Status: both parts chosen in conversation; this text waits for review.

## Intent

While a helper calculates, the main processor should do whatever else the program has to do. Today it can only do so within one block of the control flow: a loop or an `if` between a call and the use of its result makes it wait first, and placement then often uses no helper at all.

Measured in the emulator, in ticks, on two logic processors:

| Between the call and the use | One processor | Today | Written so that today's scheduler can |
|---|---|---|---|
| A call to a function that only calculates | 1,257 | 987 | 987 |
| A loop outside any function | 1,257 | 1,257 | 987 |
| An `if` that prints | 1,257 | 1,257 | 987 |
| A loop, all inside another loop | 882 | 882 | 844 |

## Goals

1. **Waits cross blocks.** The wait for a helper moves past loops, branches and calls, to just before the result is needed.
2. **Loops become functions.** A loop outside any function that only calculates can run on a helper, or move before a wait, as a function can.
3. Rows 2 and 3 of the table take at least a sixth fewer ticks than one processor. No program of the repository takes more ticks or instructions than before.
4. A program that uses no helper compiles to the same MLOG as before.

## Not goals

- Overlapping one lap of a loop with the next, and dividing a loop between helpers (step 3 of the decentralized processors design).
- Helpers that write to the main processor (step 4 of that design).
- Moving a call's start to an earlier block.

What would make this a failure even if it works: output that differs from one processor's, or a helper given a second call before the first is done.

## Rules

- The wait and the reads of its results move together, to one block that every way on from the call goes through. If there is none, as when a way returns early or loops forever, they stay.
- They pass no use of the results, no step with the same helper, and no call to a function that itself talks to a helper or that acts on a unit from a helper.
- They don't move into or out of a loop.
- The wait for a helper that may stop the program doesn't cross blocks, and nothing that the program does to the world passes it.
- The estimate of ticks counts what runs between the start and the wait.

The last but one is also a fix. Today such a wait lets a `print_flush` pass, so a program that stops on a helper shows text that it wouldn't show on one processor.

## Approaches

| Way | Trade-off |
|---|---|
| **Move waits across blocks (chosen, first)** | Covers printing, units and branches; the estimate must follow time across blocks |
| **Turn loops into functions (chosen, second)** | Reuses placement and the schedule, and lets the loop itself run on a helper; covers calculation only |
| Test now and then whether the helper is done | Every test costs an instruction, and the program must be cut into pieces by hand |

They add to each other. Only the first helps where the main processor controls units or prints. Only the second lets two loops outside functions run at once, or a loop run before the printing of a helper's result.

## Left to the builder

- How to keep the search for a placement quick, as the estimate now looks at whole functions.
- The benchmark that covers the new shapes.

It is built on the units-on-helpers work, which has to be committed first. CALLS.md gets two decisions, C13 and C14.
