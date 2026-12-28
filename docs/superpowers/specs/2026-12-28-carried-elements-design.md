# Carried elements: design

Date: 2026-12-28. Status: approved in conversation.

## Intent

A loop often reads the same array element on two laps in a row. In `while lo < hi { let s = a[lo] + a[hi]; … }` each lap moves one index, but the program finds and reads both elements again: 3 instructions wasted of about 11. Today a value is reused only where every path already has the same one, or where one computation dominates the other (OPTIMIZE.md O5, §3), so nothing is reused from lap to lap.

Measured on the 142 programs of `research/mindcode-bench`: at most 3.0% of the steps (geometric mean), 34 programs over 1%, up to 31% (`selection-sort`). It is an upper bound: it leaves out the `set`s that carrying costs, and counts recursive programs whose accesses are the stack's.

## Goals

1. Where some ways into a block have an element's name or value and the block needs it, those ways pass it on, and only the others find or read it.
2. No path runs more instructions: a read is only moved to where it would run anyway, and a value is passed only where that takes fewer instructions than it saves, each `set` counted.
3. No program of `bench` and `examples` runs more instructions. Any of the 142 that does is listed.

## Not goals

- Tests repeated on values that didn't change (0.9%, a follow-up), and strength reduction (0.06%).
- The stack's accesses in recursive functions.

What would make this a failure even if it works: output that differs, a bounds check that stops the program elsewhere, or a program that is slower because the copies took lines that tail duplication used better.

## Rules

- Bounds checks stay where they are. A read is not moved ahead of one.
- A `store`, `copy_array` or call that may write the element ends the reuse, by the aliasing rules of IR.md §4.1.
- A loop's test runs before its body's reads, so a read can't move to the way back to the header: it would run once more when the loop ends. The test is copied to each way back instead, and the read goes after it. That runs the same instructions, for a few more lines.

## Approaches

| Way | Trade-off |
|---|---|
| **A pass on the IR after storage selection (chosen)** | Sees what an access costs in the chosen storage, and can give a value a variable of its own |
| In the MLOG clean-up (CODEGEN.md G10) | Simpler, but a value whose variable was overwritten is lost, as `a[lo]` is in the example |
| Before storage selection, on `elem` | Simplest aliasing, but an element in a variable of its own costs nothing to read, and then passing it costs more |

## Left to the builder

- Whether the compiler always keeps the carried program or lets the estimate choose (CODEGEN.md G11).

OPTIMIZE.md gets decision O26.

## Outcome

- 0.5% fewer steps in the mean over the 142 programs, of the 3.0% at most: 8 run fewer (`insertion-sort` 19%, `selection-sort` 18%, `two-sum` 11%), and one more: `coin-change`, 3.3%.
- Goal 1 and goal 3 hold. **Goal 2 holds for what is found and read, not for every instruction.** Values that can't share a variable take a `set`, and an edge with code of its own may take a jump. Before tail duplication none of the 169 programs measured runs more, but 6 of 77 random loops do, by up to 5%.
- So the estimate chooses between the program with and without. Always keeping the one with was 0.9946 against 0.9948, but `09_tour` ran 6 instructions more. Generating both takes the compiler 45% longer on the programs of `bench` and `examples`.
