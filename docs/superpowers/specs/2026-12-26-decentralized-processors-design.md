# Decentralized processors: design

Date: 2026-12-26. Status: waiting for approval.

## Intent

A program given several processors should use them as equals. Today one processor directs everything: it holds every value, starts every call and waits for every result, and most helpers sit idle. Each processor added should make the program faster, and never slower.

Processors differ a lot in speed (micro 2, logic 8, hyper 25 instructions per tick), so a program says which block is which kind, and the compiler divides work by speed.

## Where it stands

Measured in the emulator, in ticks, on logic processors:

| Program | 1 processor | 4 processors |
|---|---|---|
| Three different heavy functions | 1,768 | 730 |
| Two separate chains, `f(g(x))` | 2,136 | 1,763 |
| Same function called 4 times | 1,057 | 1,057 |
| Heavy function called in a loop | 877 | 877 |
| Heavy loop outside any function | 1,053 | 1,053 |

With kinds mixed, helpers can make a program slower. The first program takes 2,500 ticks on a logic processor with a micro helper, against 1,768 without; and 626 on a hyper processor with two logic helpers, against about 566 without (calculated from the 1,768: the same program at 25 instructions per tick).

The cause is the estimate that placement uses. For the three functions it gives about 4, 38 and 70 ticks, where they take 625, 404 and 728 alone. The first looks nearly free, so it goes to the slowest processor. Estimates of loops whose number of laps isn't known are wrong by very different factors from one function to the next, so scaling them all alike would not catch this.

## Goals

1. `processors { … }` declares the processors and the kind of each block.
2. Helpers never make a program slower than its main processor alone, in any mix of kinds that the benchmarks cover.
3. Every row of the table above gets faster with four logic processors.
4. Helpers pass results directly to whichever processor needs them.
5. Independent parts of a program that control blocks or units can run on their own processors.
6. The player links the helpers to the main processor, and nothing else.

## Not goals

- Rust-style attributes such as `#[inline]`. This work only frees `#[…]` for them.
- Moving functions that take or return arrays. They stay on the main processor.
- Helpers for world processors.
- Making examples 01–07 faster. Each does one job, in 2 to 10 ticks for six of the seven, so there is nothing separate to move. Programs that gain from goal 5 do several jobs in one file, such as drawing a display while moving units.

What would make this a failure even if it works: results that differ from one processor's for calculations, a group of processors that hangs after one is rebuilt, or linking that players have to do between helpers.

## Decided

By the user:

- Which kind each block is must be specified, since their speeds differ.
- `#[…]` is for Rust features that Mist may get, so processors are a declaration, not an attribute.
- Helpers may control blocks and units, so actions within a pass may happen in another order than on one processor.

Proposed in the conversation and agreed to: the exact syntax below, `#[world]` moving into it, an error for mixed counts, and the five steps and their order.

## Approaches

**Saying which processors there are**

| Way | Trade-off |
|---|---|
| **Declaration with names, or one count (chosen)** | Names match what the game shows; a count is short where order can't matter |
| Counts for every kind (today) | Short, but hides the order to link in, which nothing checks |
| Names only | One form, but four logic processors need four entries |
| A list in link order | Shortest, but the reader counts positions |
| An attribute | Means the wrong thing: in Rust, `#[…]` is about the next item |

**How processors work together**

| Way | Trade-off |
|---|---|
| **Direct messages, planned by the compiler (chosen)** | No middleman and no extra blocks; the compiler must plan who writes what |
| The main processor stays in the middle, with more split up | Least work, but every value still goes through one processor |
| A shared list of jobs that idle processors take from | Balances itself, but MLOG can't read and change a value in one step, so two processors could take the same job; it also needs a memory block |

## Step 1: the declaration

```mist
processors { main: hyper, processor1: logic, processor2: micro }   // name each block
processors { logic: 4 }                                            // all the same kind
processors { main: world }                                         // a world processor
```

- It is a top-level declaration, at most one, in the program's own file and not in a module. It ends with `}`, so it takes no `;` (GRAMMAR.md D6).
- `processors` becomes a keyword. `main`, `micro`, `logic`, `hyper` and `world` stay ordinary names.
- **Named form:** `main` is required. The others are `processor<n>`, as the game names the links of the main processor; numbers may be left out. A block that the program also declares with `link` or `remote` is an error. The main processor can be of any kind.
- **Count form:** exactly one kind, from 1 to 32 processors, the main one included. Helpers are numbered after any processor the program links itself, as today.
- **Mixed counts** are an error that gives the line to write:

  ```text
  error: name each processor when their kinds differ:
    processors { main: hyper, processor1: logic, processor2: logic }
  ```

- **World:** `main: world` replaces `#[world]`. Any other processor beside it is an error, since a world processor has no helpers.
- **Attributes:** no attribute exists afterwards. `#[parallel(…)]` and `#[world]` are errors that give the declaration to write; any other is an unknown attribute.

This breaks every program with either attribute. In the repository: example 10, the two parallel benchmarks, the guides, the specs, and the grammars and templates of the JetBrains and Zed editors.

## Step 2: placement by speed, and checking the blocks

**Placement.** Each function's cost becomes a range instead of one number. Loops with a known number of laps count exactly; the others count from one lap up to many. A function moves

- to a processor at least as fast as where it is, if the usual estimate says that it saves time;
- to a slower one, only if it also saves time with that function at the high end of its range and all other work at the low end.

**Starting.** At its start, the main processor waits until every helper that has work is linked, is of the declared kind (`sensor` of `@type`), and says that it is running the program meant for it. While it waits, one of its variables names the block that it is waiting for, so that a player can see it in the game's variable list. Today a missing helper silently gives `null` results.

**Report.** `--report` lists each processor's block name, kind, work and estimated ticks.

## Step 3: dividing work

- **Copies of a function.** Placement decides for each call, not each function, so two calls of one function can run at once on two helpers that both hold it.
- **Loops.** A loop can be divided between processors when
  - it counts from a start to an end by a fixed step, and never leaves early;
  - its laps only calculate: no blocks, units, printing, or arrays written;
  - all it carries from lap to lap is counts, sums, minimums, maximums, and `and` or `or` of conditions;
  - the result is exactly that of one processor. A sum qualifies only if its terms are proved whole and either it is proved to stay below 2^53, or its terms are proved not negative. In the second case the total is tested afterwards, and at 2^53 or more the loop runs again undivided.
- **Shares follow speed.** Hyper, logic and micro take laps 25 : 8 : 2, so 350 equal laps split 250 / 80 / 20. Laps often grow longer as a loop goes on, so shares must not be one block of laps each, with the longest all on one processor.
- **Only when it pays.** The number of laps is known when the loop starts. A test there runs the loop undivided when it is too short to pay for the messages.

A heavy loop outside any function, or inside one that stays, is divided in the same way.

## Step 4: direct messages

The game lets a processor read and write the variables of any processor of its team that it has as a value, linked or not (`LogicBlock.readable` and `writable`, build 160.8). So the main processor gives each helper the processors that it needs, itself included, and no other links are needed. **This is from the source and must be confirmed in the game before step 4 is released.**

- **Results are pushed.** A helper writes its result into the processor that needs it next, the main one or another helper, and then a flag. The receiver waits on its own variable, one instruction per test.
- **One writer and one reader** for each message variable, and a flag that the writer sets and the reader clears. Neither can then overwrite what the other still needs.
- **Stopping** works as today: a helper that stops says so to whoever waits for it, and so on up to the main processor, which stops.
- **Recovery.** Blocks get destroyed and rebuilt. Whoever waits also watches for this, as waiting time is free. When a helper is lost, the main processor goes back to its start, waits, introduces everyone again and begins a new pass. No message from before counts afterwards.

## Step 5: independent parts

The compiler splits a pass into parts, and gives a part its own processor when the estimate says that it pays. A **pass** is the program from top to end, or one lap of an endless loop around all of it.

Two parts are independent when they have none of these in common:

- a variable that either changes. Values computed before both are passed to them.
- a block that either controls or writes to. Two parts may read the same block.
- a type of unit that both bind. Units bound by value, as from a radar, count as every type.
- a text or draw buffer: printing and its flush stay together.

These stay on the main processor: `expose` and `remote` variables, `@links` and `get_link`, `wait`, and arrays that more than one part uses.

- **What stays guaranteed.** Each part does its own actions in order. All parts finish a pass before the next begins. A part that stops the program stops all of it.
- **What changes.** Actions of different parts in one pass may happen in any order.
- **Blocks are passed as arguments in every pass,** so a rebuilt block works again without a restart.
- **Range.** A helper must itself be in range of the blocks that it controls: 10 tiles for micro, 22 for logic, 42 for hyper. The compiler can't see positions, so `--report` lists the blocks that each processor must reach. Flushing to a display or message, and reading sensors, need no range.

## Checking it

- **Correctness.** The tests run a program and its helpers together in the emulator and compare with the reference interpreter on one processor. For step 5 they compare each part's actions in order, and that no action crosses into another pass. Tests assert the literal output too, as the two share the lowering.
- **The emulator** must learn the kind of a processor, processors as values, and helpers that are missing, late, of the wrong kind, or rebuilt during a run.
- **Speed.** The five programs of the table become benchmarks, each with four logic processors, logic with micro, and hyper with logic. None may take more ticks than its main processor alone, and all five must be faster with four logic processors.
- **Without the declaration, nothing changes:** the golden files of all other programs stay the same.
- **In the game,** by the user, before steps 4 and 5 are released: writing to a processor that isn't linked, and controlling a block through a value from another processor.

## Order and size

This is a project of five steps, in the order above. Each one passes all tests, updates its documents and can be used on its own.

Documents: GRAMMAR.md D17 becomes the reservation of `#[…]`, and D30 is the declaration. CALLS.md C7 and C8 change, with new decisions for messages, dividing work and independent parts. MINDUSTRY.md W10, DECISIONS.md V8, TODO.md, the guide's pages on several and world processors, and the changelog follow.

## Calls made while writing this

These weren't discussed, and can be changed:

- The main processor waits, and doesn't stop, when a helper is missing or of the wrong kind.
- After a helper is rebuilt, the unfinished pass is dropped and a new one begins, so a few actions may happen twice.
- A slower processor gets work of unknown length only through divided loops, where the length is known when it starts. A program with one logic and one micro processor may therefore leave the micro one idle.
- `processors { main: logic }`, without helpers, is allowed and changes nothing.

## Left to the builder

- The names of the message variables, and how a restart is told from an old message.
- How many laps the high end of the range is, and how the shares of a loop are interleaved. The benchmarks decide.
- How the search for a placement stays quick with calls, loops and parts to place.
