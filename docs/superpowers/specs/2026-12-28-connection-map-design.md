# Connection map: design

Date: 2026-12-28. Status: approved in conversation.

## Intent

Someone who compiles a program for several processors should see how to wire it up in the game, without working the links out from the MLOG.

## Goals

1. After compiling a program that declares helpers, `mist` shows what to link to the main processor, in which order, and which file goes where.
2. The MLOG on standard output and in files stays the same.

## Not goals

- Checking the links in the game: step 2 of the decentralized processors design.
- Helpers that write to the main processor: step 4 of that design. The links stay the same with it.
- One map for programs joined by `expose` and `remote`. They are compiled apart, so each map shows its own side.

What would make this a failure even if it works: a map that leaves out a block the program needs, or an order that gives a processor another number than the program uses.

## What it shows

```text
Connections (link processors in this order):
  main (logic)            work.mlog
  ├─ processor1 (micro)   no program; link it to keep the numbering
  ├─ processor2 (logic)   work.processor2.mlog, runs primes_below
  ├─ message1
  └─ bank1                memory
Link from main only: helpers need no link back.
Not needed: processor3
```

- **When.** Whenever the program declares helpers, without a flag. If no helper is used, it says so.
- **Where.** Standard error. Without `-o` it leaves out the file names.
- **Order.** Processors by number, those of `remote` and `link` included, then the other linked blocks, then those of `--memory` and `--stack` that the program uses.
- **Numbering.** The game gives a linked processor the lowest free number (MINDUSTRY.md W1). An idle processor numbered below one that is used is therefore linked too. Idle ones above the last that is used aren't needed.

## Approaches

| Way | Trade-off |
|---|---|
| **Standard error, always (chosen)** | Seen without asking, and the MLOG stays as it is |
| Part of `--report` | Quieter, but missed by whoever doesn't ask for it |
| Comments in the MLOG | Travels with the program, but uses up the processor's character limit |

## Left to the builder

- Where the map is built, and how it learns of idle helpers and of the functions each one runs.
- The words for a number that nothing declares, below one that is used.

Tests, CALLS.md C8, the guide's page on several processors and the changelog go with the change. It is built on top of the uncommitted units-on-helpers work.
