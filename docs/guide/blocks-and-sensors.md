# Blocks and sensors

Reading and controlling the buildings around a processor. Next: [Units](units.md). The complete list of operations is in the [Mindustry reference](../MINDUSTRY.md).

## Link a block

`link` gives a linked block a name, at the top level of the program:

```mist
link chest = container1;
link smelter = smelter1;

smelter.set_enabled(chest.sensor(@silicon) < 300);
```

The second name is the one that the game shows when you link the block. It is the last part of the block's kind, and a number:

| Block | Name | Block | Name |
|---|---|---|---|
| Message | `message1` | Thorium reactor | `reactor1` |
| Logic display, large logic display | `display1` | Silicon smelter | `smelter1` |
| Memory cell, memory bank | `cell1`, `bank1` | Any drill | `drill1` |
| Micro, logic or hyper processor | `processor1` | Any unit factory | `factory1` |
| Container, vault | `container1`, `vault1` | Sorter, unloader | `sorter1`, `unloader1` |
| Core: shard, foundation, nucleus | `shard1`, `foundation1`, `nucleus1` | Switch | `switch1` |
| Duo, ripple and other turrets | `duo1`, `ripple1` | Any conveyor | `conveyor1` |

- The number depends on the order in which you link. If two blocks trade names, relink them or change the program.
- If a name in your program isn't linked, nothing warns you: MLOG skips what it can't find. Check the names first when a program does nothing.
- A processor only controls blocks that are **linked** to it. It can read others, but `set_enabled`, `aim` and `configure` do nothing to them.
- A link is visible inside functions, and is a `Building` like any other, so it can be an argument.

## Sense

`building.sensor(@property)` reads a property, and the property decides the type of the result:

```mist
link reactor = reactor1;

let heat = reactor.sensor(@heat);            // number
let is_on = reactor.sensor(@enabled);        // bool
let team = reactor.sensor(@team);            // Team
let kind = reactor.sensor(@type);            // Block
let fuel = reactor.sensor(@thorium);         // number: how much it holds

if is_on and heat > 0.5 and kind == @thorium-reactor { reactor.set_enabled(false); }
```

Common properties:

| | |
|---|---|
| State | `@health`, `@maxHealth`, `@enabled`, `@dead`, `@efficiency`, `@progress`, `@heat` |
| Place | `@x`, `@y`, `@rotation`, `@size`, `@range` |
| Contents | `@totalItems`, `@itemCapacity`, `@firstItem`, `@totalLiquids`, `@liquidCapacity`, `@ammo`, `@ammoCapacity` |
| Power | `@totalPower`, `@powerCapacity`, `@powerNetIn`, `@powerNetOut`, `@powerNetStored`, `@powerNetCapacity` |
| Kind and owner | `@type`, `@team` |

[All of them](../MINDUSTRY.md#3-sensing) are in the reference.

To read an amount, sense an item or a liquid, which may be in a variable:

```mist
link vault = vault1;
link display = message1;

for item in [@copper, @lead, @titanium] {
    print(item, ": ", vault.sensor(item), "\n");
}
display.print_flush();
```

Properties such as `@health` are only for `sensor`. They can't be kept in a variable.

A `-` can be part of a name after `@`, as in `@phase-fabric`. So `@links-1` is one unknown name: write `@links - 1`.

## Control

| | |
|---|---|
| `b.set_enabled(on)` | turn it on or off |
| `b.configure(value)` | set a sorter's or unloader's item, a factory's unit, …; `null` clears it |
| `b.aim(x, y, fire)`, `b.aim_unit(unit, fire)` | point a turret, and shoot while `fire` is true |
| `b.set_color(color)` | color an illuminator |
| `b.config_item()`, `b.config_unit()`, … | what it is set to |

A block that was turned off stays off, even if the program then does nothing more. It comes back on when the processor is removed or unlinked from it.

This sorter always lets through what the vault has least of:

```mist
link sorter = sorter1;
link vault = vault1;

let mut scarce = @copper;
let mut least = vault.sensor(@copper);
for item in [@lead, @graphite, @silicon, @titanium] {
    let amount = vault.sensor(item);
    if amount < least {
        scarce = item;
        least = amount;
    }
}
sorter.configure(scarce);
```

## Every linked block

`for b in links()` goes over all linked blocks, so a program can work with them without knowing their names:

```mist
link display = message1;

let mut reactors = 0;
for b in links() {
    if b.sensor(@type) == @thorium-reactor {
        reactors += 1;
        let is_cooled = b.sensor(@cryofluid) > b.sensor(@liquidCapacity) / 2;
        b.set_enabled(is_cooled);
    }
}
print("Reactors: ", reactors);
display.print_flush();
```

`@links` is how many there are, and `get_link(i)` gives the one with number `i`, from 0.

## Turrets and radar

A turret, or any other building with a range, can look for units. `radar` takes three filters that must all fit, and which of the units to pick:

```mist
link turret = ripple1;

let target = turret.radar(UnitFilter::Enemy, UnitFilter::Ground, UnitFilter::Any, Pick::Nearest);
if target != null {
    turret.aim_unit(target, true);
}
```

- `UnitFilter`: `Any`, `Enemy`, `Ally`, `Player`, `Attacker`, `Flying`, `Boss`, `Ground`.
- `Pick`: `Nearest`, `Farthest`, and `Highest…` or `Lowest…` of `Health`, `Shield`, `Armor` and `MaxHealth`.
- They must be written in the call: the game needs to know them when the program is loaded.
- The result is a `Unit`, or `null` if there is none.

## Memory cells and banks

A memory block keeps numbers that other processors, and later passes, can read. A cell has the addresses 0 to 63, and a bank 0 to 511:

```mist
link cell = cell1;

let passes = cell.read(0) + 1;
cell.write(0, passes);
print("Passes: ", passes);
```

To give a memory block to the compiler for its arrays, don't link it with `link`: name it on the command line, `--memory cell1`. One block can't be used in both ways.

## The game's variables

| | |
|---|---|
| `@this`, `@thisx`, `@thisy` | the processor and its position |
| `@unit` | the unit bound to it, or `null` |
| `@links`, `@ipt` | how many links; how many instructions it runs in a tick |
| `@time`, `@tick`, `@second`, `@minute` | the time of the map, in milliseconds, ticks (60 a second), seconds and minutes |
| `@waveNumber`, `@waveTime` | the wave, and the seconds until the next |
| `@mapw`, `@maph` | the size of the map, in tiles |
| `@itemCount`, `@liquidCount`, `@unitCount`, `@blockCount` | how much content there is, for `lookup_item(i)` and the like |
