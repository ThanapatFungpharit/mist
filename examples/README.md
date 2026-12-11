# Examples

Each program compiles to MLOG that fits a processor:

```sh
uv run mist examples/02_reactor_safety.mist -o reactor.mlog
```

Then paste the MLOG into a processor, using the game's "Import from clipboard". Link the blocks a program names with `link`, such as `reactor1` or `message1`. A program runs again from the top when it ends, so each one is written as a single pass.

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
| `09_tour.mist` | A tour of every language feature: scores linked buildings, draws a bar chart, sends a poly to the weakest, prints a report | `message1`, `display1`, any buildings |
| `10_helper_processors.mist` | Four number-theory workloads, one per processor: `#[parallel]` moves the heavy functions to helper processors | `message1`, three more processors |

Settings, such as the item to carry or the area to scan, are `let`s at the top of each program.

`10_helper_processors.mist` uses `#[parallel(…)]` (GRAMMAR.md D17): compile it with `-o`, which writes `out.mlog` for the main processor and `out.processorN.mlog` for each helper, and paste each file into its own processor.

`tests/test_examples.py` compiles every example and checks that the MLOG behaves as the program does.
