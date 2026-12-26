# Faster game programs: design

Date: 2026-12-26. Status: approved in conversation; the two corrections below came from the game's source afterwards.

## Intent

Programs that control units and buildings should run fewer instructions, so that they react faster. The 142 programs compared with Mindcode never touch a unit or a building, so what is wasted there went unseen.

| Program | Waste | Steps |
|---|---|---:|
| `world-processors.md`, first program | senses a core's position again, adds 0 | 6 of 31 |
| README, first program | a test whose answer can't matter | 8 of 78 |
| `06_item_transport`, delivering | senses the container's position again, copies `@unit` | 3 of 17 |

## Goals

1. A fact of a building is sensed once where that is safe.
2. A test that can't change where the program goes is dropped.
3. `@unit` isn't copied while the unit is still bound, and `+ 0` goes where the game reads `null` as 0.
4. Game programs are in `bench/`.

## Not goals

- `@health`, items, heat and everything else that changes: read every time, as written.
- Choosing better among speed levels: a perfect choice would save 0.6% over 165 programs, and seven other rules saved nothing.
- Cheaper bounds checks, and the 11 seconds `09_tour` takes to compile. Each is a job of its own.

What would make this a failure even if it works: a program that acts on a stale reading, or one that runs more steps than before.

## What the game's source says

Build 160.9 (`BuildingComp.sense`, `LExecutor`). Its logic instructions are those of 160.8.

- `@type`, `@size`, `@maxHealth`, `@liquidCapacity` and `@powerCapacity` follow from the block, which a building keeps for life.
- **`@itemCapacity` isn't fixed**: a core's grows with the containers next to it, which report the core's, and a unit factory's follows the rules. It is read every time.
- **A position can change**: a unit or a conveyor may carry the building off. So a reading is used again only while the program has not waited, gone round a loop or called a function since, nor picked up or put down a load.
- `move`, `approach`, `pathfind`, `within`, `target`, `mine`, `spawn` and `control shoot` read numbers with `LVar.num`, where `null` is 0.

## Approaches

| Way | Trade-off |
|---|---|
| **Reuse on every path without a loop, a wait or a call** (chosen) | One rule for all the facts. Leaves a reading inside a loop that could move out of it |
| Treat the facts as constants, as content's are (W9) | Also moves them out of loops, but a `while true` would keep the position of a building that was carried off, or of the block a link named before |
| Reuse any reading, `@health` too | Saves more, but two readings that the player wrote may be there to see a change |

Tests are dropped in the IR, where the comparison is still known, not on the MLOG lines. The bound unit is followed by a data flow over the whole function, in place of a look at a block's one predecessor.

## Left to the builder

Names, where the passes run, and which programs go in `bench/`.
