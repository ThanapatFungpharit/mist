# Examples

Complete programs to paste, read and change. Each fits a processor. With `mist` [installed](../docs/guide/getting-started.md#install-the-compiler), or with `cargo run --release -p mist-cli --` in its place:

```sh
mist examples/02_reactor_safety.mist -o reactor.mlog
```

Then paste the MLOG into a processor (**Edit**, **Load from Clipboard**), and link the blocks that the program names with `link`, such as `reactor1` or `message1`. A program runs again from the top when it ends, so each one is written as a single pass.

| Program | What it does | Links |
|---------|--------------|-------|
| `01_formation.mist` | Every poly circles the processor, evenly spaced on a turning ring | none |
| `02_reactor_safety.mist` | Turns a thorium reactor off while its cryofluid is under half, and shows the state | `reactor1`, `message1` |
| `03_reactors_safety.mist` | The same for every linked thorium reactor | `message1`, any number of reactors |
| `04_repair_patrol.mist` | A poly circles a building and heals damaged buildings near it | `vault1` (any building) |
| `05_drone_mining.mist` | A poly mines the nearest ore and empties itself into a container when full | `container1` |
| `06_item_transport.mist` | A poly carries one item from the core to a container | `container1` |
| `07_conveyor_upgrade.mist` | A poly replaces copper conveyors in an area with titanium ones | none |
| `08_primes.mist` | Sums the primes up to 4999 with an odd-only sieve of Eratosthenes | `message1` |
| `09_tour.mist` | A tour of nearly every language feature: scores linked buildings, draws a bar chart, sends a poly to the weakest, prints a report | `message1`, `display1`, any buildings |
| `10_helper_processors.mist` | Four number-theory workloads, one per processor: `processors` moves the heavy functions to helper processors | `message1`, three more processors |
| `12_vectors.mist` | A poly patrols a square and repairs what is damaged inside: `std/vector`, an operator and an `overload` of `approach` | `message1` |

Settings, such as the item to carry or the area to scan, are at the top of each program.

`10_helper_processors.mist` declares `processors { logic: 4 }` (GRAMMAR.md D30): compile it with `-o`, which writes `out.mlog` for the main processor and `out.processorN.mlog` for each helper, and paste each file into its own processor.

`crates/mist/tests/suite/examples.rs` compiles every example and checks that the MLOG behaves as the program does.

`11_inter_processor/` (`boss.mist` and `worker.mist`) is one example for two processors that share variables by name (MINDUSTRY.md W6, W7). The boss runs on the main processor and the worker on another. They are a pair because neither works alone.

| Program | Runs on | What it does | Links |
|---------|---------|--------------|-------|
| `11_inter_processor/worker.mist` | a processor of its own | Counts the primes below each size the boss asks for | none |
| `11_inter_processor/boss.mist` | the main processor | Asks the worker three questions and prints the answers | `processor2`, the worker |

Setup in the game:

1. Compile each program: `mist examples/11_inter_processor/worker.mist` and `mist examples/11_inter_processor/boss.mist`.
2. Paste `worker.mist` into a logic processor, and `boss.mist` into another.
3. Link the worker's processor in the boss's program as `processor2`: the boss's `remote` line names that block.

The worker answers each question by number (`request`/`answered`), so the boss never reads an answer meant for another question.
