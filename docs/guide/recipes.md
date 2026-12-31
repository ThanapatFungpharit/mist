# Recipes

Short programs for common jobs. Find the job, copy the program, change the names after `link` to those that the game shows, and [paste it](getting-started.md#put-it-in-the-game). You don't need to have read the rest of the guide.

| I want to … | |
|---|---|
| keep a machine from making too much | [Stop at a full stock](#stop-at-a-full-stock) |
| save power when the batteries run low | [Turn things off when power is low](#turn-things-off-when-power-is-low) |
| turn many blocks on and off at once | [One switch for everything](#one-switch-for-everything) |
| count, or remember what happened before | [Remember between passes](#remember-between-passes) |
| do something every few seconds | [Do something now and then](#do-something-now-and-then) |
| have a unit stay with me | [A unit that follows you](#a-unit-that-follows-you) |
| keep a reactor from exploding | [`02_reactor_safety.mist`](../../examples/02_reactor_safety.mist), or [`03_reactors_safety.mist`](../../examples/03_reactors_safety.mist) for many |
| mine, carry or repair with units | [`05_drone_mining.mist`](../../examples/05_drone_mining.mist), [`06_item_transport.mist`](../../examples/06_item_transport.mist), [`04_repair_patrol.mist`](../../examples/04_repair_patrol.mist) |
| aim a turret | [Turrets and radar](blocks-and-sensors.md#turrets-and-radar) |
| sort the item that is scarce | [Control](blocks-and-sensors.md#control) |
| show a chart of a vault | [Drawing](displays-and-text.md#drawing) |

If a program does nothing, [Troubleshooting](troubleshooting.md#the-program-does-nothing) has a list to go through.

## Stop at a full stock

This smelter stops at 800 silicon and starts again below 500. With a single limit it would turn on and off all the time, as each item taken out crosses it.

```mist
link smelter = smelter1;
link stock = vault1;

const START = 500;
const STOP = 800;

let amount = stock.sensor(@silicon);
if amount < START {
    smelter.set_enabled(true);
} else if amount >= STOP {
    smelter.set_enabled(false);
}
```

Between the two limits, the program leaves the smelter as it is. `STOP` can't be more than the block holds of one item, or it is never reached: a vault holds 1,000, a container only 300.

## Turn things off when power is low

Link a battery or a power node of the grid, and the machine that can wait:

```mist
link grid = battery1;
link machine = smelter1;

let capacity = grid.sensor(@powerNetCapacity);
if capacity > 0 {
    let charge = grid.sensor(@powerNetStored) / capacity;
    if charge < 0.2 {
        machine.set_enabled(false);
    } else if charge > 0.6 {
        machine.set_enabled(true);
    }
}
```

`@powerNet…` is about the whole grid, whichever of its blocks you ask. A grid without batteries has a capacity of 0, and the program then changes nothing.

## One switch for everything

Link a switch, then all the blocks that it should control:

```mist
link lever = switch1;

let on = lever.sensor(@enabled);
for b in links() {
    if b != lever { b.set_enabled(on); }
}
```

The test leaves out the switch itself: turned off by the program, it would look as if you had done it.

## Remember between passes

A program starts over at its end, and `let` starts afresh with it. A variable declared with `expose` keeps its value. This one counts how often a switch was turned on:

```mist
link lever = switch1;
link display = message1;

expose count: number;
expose was_on: bool;

let on = lever.sensor(@enabled);
if on and not was_on { count += 1; }
was_on = on;

print("Turned on ", count + 0, " times");
display.print_flush();
```

Both start as `null`, which counts as 0 and false but prints as `null`: that is what `count + 0` is for. Other processors can read them too: see [Exposed variables](several-processors.md#exposed-variables).

## Do something now and then

`wait(5)` stops the whole program for five seconds. To go on with the rest meanwhile, remember when it is time again:

```mist
link reactor = reactor1;
link display = message1;

expose next_report: number;

// In every pass. It stays off, also once it has cooled down.
let heat = reactor.sensor(@heat);
if heat > 0.5 { reactor.set_enabled(false); }

// Every 5 seconds.
if @time >= next_report {
    next_report = @time + 5000;
    print("Heat: ", floor(heat * 100), "%");
    display.print_flush();
}
```

`@time` is in milliseconds.

## A unit that follows you

```mist
ubind @poly as u {
    let player = u.radar(UnitFilter::Player, UnitFilter::Ally, UnitFilter::Any, Pick::Nearest);
    if player != null {
        u.approach(player.sensor(@x), player.sensor(@y), 5);
    } else {
        u.move(@thisx, @thisy);
    }
}
```

Each pass binds the next poly, so all of them follow you. A unit sees only as far as it shoots, and one that doesn't see you flies to the processor: meet them there. For a single one, see [Several units, several jobs](units.md#several-units-several-jobs).

## Where to go next

- [`examples/`](../../examples/README.md) has longer programs, with their settings at the top.
- [Language basics](language-basics.md) explains what these programs are made of.
