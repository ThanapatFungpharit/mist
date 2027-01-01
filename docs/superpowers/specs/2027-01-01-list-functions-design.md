# Functions for lists, arrays and numbers: design

Date: 2027-01-01. Status: built.

## Intent

Projects written in Mist kept writing the same loops by hand: take out what fails a test, find where something is, count, sort by a key. They are easy to get subtly wrong, and the obvious way is often the slow one. The library should have them, at the cost of a good loop written by hand.

## What is added

| Function | On | Gives |
|---|---|---|
| `v.retain(\|x\| test)` | `Vec` | Keeps the elements that pass, in their order |
| `v.index_where(\|x\| test)` | `Vec`, arrays | Where the first element that passes is, or -1, as `index_of` does |
| `v.count(\|x\| test)` | `Vec`, arrays | How many elements pass |
| `v.sort_by(\|x\| key)` | `Vec`, arrays | Sorts by a number, lowest first. Equal ones keep their order |
| `x.clamp(low, high)` | `number` | `x`, but at least `low` and at most `high` |
| `x.rescale(a, b, c, d)` | `number` | `x` moved from the scale `a` to `b` onto the scale `c` to `d`. Not clamped |

```
units.retain(|u| !u.sensor(@dead));
needs.sort_by(|n| n.filled());
let at = table.index_where(|p| p.pid == pid);
if at >= 0 { table[at].state = State::Done; }
```

A test gets a reference, `func(&T) -> bool`, so elements that move work too. A number is then read with `*x`.

## Rules

- **No import.** They are there as `push` and `index_of` are. A program that uses none gets the same MLOG as before.
- **No exception to S52.** They are functions of the library like any other. A program that already adds a `count` to `Vec` gets the error of today, which names the fix: "'Vec' has a function 'count' already: write 'overload func' to add a version of it". With `overload`, a call takes the topmost version that fits its arguments. Functions outside of `impl` blocks, such as `func clamp(…)`, never clash. The changelog lists the new names, as this can stop a program from compiling.
- **A clash that comes from a trait gets a better error.** With `impl Count for Vec<T, CAP>`, where the trait has a `count`, the error of today has no position, and its advice is itself an error, as a trait's functions can't be `overload` (S43). That is so already for `push` and the others. It will point at the function in the `impl` block, and say to give the trait's function another name.
- **`sort_by` is an insertion sort**: fast for the short lists that fit a processor, slow for hundreds of elements. The guide says so.
- `rescale` with `a == b` divides by 0, which the game turns into 0, so it gives `c`.

## Measured in the prototype

In a prototype, in the emulator, on lists of about 30 numbers. Instructions run:

| | By hand | Library |
|---|---|---|
| `retain`, against `remove` in a loop | 1,351 | 463 |
| `retain`, against filling a second list | 552 | 463 |
| `index_where` | 158 | 158 |
| `count` on a `Vec` | 280 | 280 |
| `count` on an array | 116 | 116 |
| `sort_by` on a `Vec` | 3,229 | 3,017 |
| `clamp` and `rescale` | 6 | 7 |
| stock-balancer, with `sort_by` on its array | 284 | 148 |

- The loop for `clamp` and `rescale` had its scale worked out by hand, which is the one instruction.
- stock-balancer swaps neighbours, and the library moves them along, which is less work. It also compiles to 943 lines, from 248, as the compiler spends free lines on speed.

## Goals

1. None runs more instructions than the plain loop for the same work, in the table above.
2. No program of `bench` and `examples` changes its MLOG.
3. tinyux, stock-balancer and a copy of item-transfer, rewritten with them, print the same as before. Their source length, lines and instructions are reported, also where they get worse.

## Not goals

- `find`, `any`, `all`, `min_by` and `max_by`. They were on the first list, but no project needed them: every search wanted the position, to change the element there. `index_where(…) >= 0` is `any`.
- `map` and `filter` to a new list, and chains of them: each step would copy the list.
- `std/pointer`, `std/draw`, `std/queue`, `std/time` and `std/grid`, which get designs of their own.

## Approaches

| Way | Trade-off |
|---|---|
| **Always there, under S52 as it is (chosen)** | Nothing to import, and no new rule. A program with its own `count` on `Vec` stops compiling until it says `overload` |
| Always there, the program's own first | No program stops compiling, but it needs an exception in the checker. Turned down: no exceptions |
| A module, `std/list` | Can't clash, but hides what nearly every program could use, and `push` and `retain` would come from two places |

## Tasks

1. The functions: `vec.mist`, a file for arrays, and `number.mist`. Tests assert the literal output, for empty and full lists, for structs and for units.
2. The error for a clash that comes from a trait, with its exact text in a test. Tests that S52 holds for them: the error without `overload`, and both versions called with it, in a program and in a module.
3. SEMANTICS.md (S31, S44 and the table), the guide (lists, library, recipes), the changelog, and completion and hover in the language server.
4. The three rewritten projects, and the measurements of the goals.

## Outcome

The MLOG of all 172 programs of `bench`, `examples` and the comparison with Mindcode is the same as before (goal 2). The decision is SEMANTICS.md S56. Instructions run, with the same output:

| | By hand | Library |
|---|---|---|
| `retain` on 31 numbers, against `remove` in a loop | 1,351 | 423 |
| `retain` on 31 numbers, against filling a second list | 552 | 423 |
| `index_where`, `count` on a `Vec`, `count` on an array | 158, 280, 116 | 158, 280, 116 |
| `sort_by` on 31 numbers | 3,229 | 2,282 |
| `clamp` and `rescale` | 6 | 7 |
| `retain` on 16 numbers, 200 times: some go, none goes | 137,559, 36,189 | 41,259, 32,989 |
| `retain` on 4 numbers, 200 times: some go, none goes | 15,196, 10,632 | 15,493, 12,803 |
| `retain` on 8 numbers, a length that only the run knows | 181 | 171 |
| `retain` on 8 numbers, a length known to the compiler | 92 | 115 |
| stock-balancer | 284 | 148 |
| tinyux, 2,000 passes | 67,732 | 66,121 |
| item-transfer, 1,000 passes with 4 units | 79,927 | 94,913 |
| item-transfer, 1,000 passes without units | 11,010 | 21,009 |

- **Goal 1 is missed for `retain` where the compiler knows the length of the list**, by 25% on 8 elements, **and on very short lists**, by 2% to 20% on 4 elements, and by about 10 instructions for each call on an empty list. Five ways to write it were measured on eight programs, and none was best on all. The one of the prototype made tinyux run 56% more: it wrote the length each time. The one chosen writes nothing before the first element that goes.
- **item-transfer is faster by hand**, as its loop takes out dead units and moves the others in one pass, where `retain` needs one of its own. Against a loop by hand that only takes out, in the order kept, `retain` runs 4% less with 4 units.
- Source lines: stock-balancer 50 to 37, item-transfer 58 to 51, tinyux 239 to 234. Compiled lines: 248 to 943, 471 to 994, 987 to 992.
