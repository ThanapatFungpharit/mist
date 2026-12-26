# Units

Commanding units with `ubind`. Before: [Blocks and sensors](blocks-and-sensors.md). Next: [Displays and text](displays-and-text.md).

## Bind a unit

A processor controls one unit at a time, the one that is **bound** to it. In Mist, that is a block:

```mist
link post = vault1;

ubind @poly as u {
    u.move(post.sensor(@x), post.sensor(@y));
} else {
    print("no poly");
}
```

- `ubind @poly as u { … }` binds a poly and runs the block with it as `u`.
- The `else` block runs when there is none. It is optional.
- Each time `ubind` runs with a type, it takes the **next** unit of that type. As the program starts over at its end, it goes through all your polys, one in each pass.
- `ubind` also takes a `Unit`, such as one that `radar` found, if it is on your team.

`u` exists only in the block, where the unit is sure to be bound. So the compiler can refuse what would command the wrong unit, or none: a copy of `u`, a nested `ubind`, or a command outside the block.

## Commands

| | |
|---|---|
| `u.move(x, y)` | go there |
| `u.approach(x, y, radius)` | go near it |
| `u.pathfind(x, y)`, `u.auto_pathfind()` | go there over ground; go to the enemy |
| `u.within(x, y, radius)` | is it near? |
| `u.stop()`, `u.idle()` | stop everything; stop moving only |
| `u.aim(x, y, fire)`, `u.aim_unit(unit, fire)` | aim, and shoot while `fire` is true |
| `u.mine(x, y)` | mine an ore |
| `u.take_item(from, item, amount)`, `u.drop_item(to, amount)` | move items |
| `u.build(x, y, block, rotation)`, `u.deconstruct(x, y)` | build and take down |
| `u.set_flag(n)`, `u.sensor(@flag)` | a number of your own on the unit |

Positions are in tiles. Commands take effect over time: `move` tells the unit where to go and doesn't wait until it arrives. So a program looks at the unit in each pass and gives the command that fits now:

```mist
link chest = container1;
const ORE = @copper;

ubind @poly as u {
    if u.sensor(@totalItems) >= u.sensor(@itemCapacity) then {
        let x = chest.sensor(@x);
        let y = chest.sensor(@y);
        u.approach(x, y, 2);
        if u.within(x, y, 3) then { u.drop_item(chest, u.sensor(@totalItems)); }
    } else {
        let spot = u.locate_ore(ORE);
        if spot.found then {
            u.approach(spot.x, spot.y, 2);
            u.mine(spot.x, spot.y);
        }
    }
}
```

Taking and dropping items only works near the building, and the game lets a unit do it only every so often. Repeating the command in each pass takes care of both.

## Find things

`locate_building`, `locate_ore`, `locate_damaged` and `locate_spawn` search the map around the unit. They give a `Spot`, with the fields `found`, `x`, `y` and `building`. **Test `found` first**: the others mean nothing when it is false.

```mist
ubind @poly as u {
    let core = u.locate_building(BlockGroup::Core, false);
    if core.found then {
        u.approach(core.x, core.y, 4);
        u.take_item(core.building, @silicon, 20);
    }
}
```

- The second argument says whether to look for an enemy's building.
- `building` is `null` for another team's building until the unit is near.
- `BlockGroup`: `Core`, `Storage`, `Generator`, `Turret`, `Factory`, `Repair`, `Battery`, `Reactor`.

`u.get_block(x, y)` and `u.get_building(x, y)` tell what is at a place near the unit, and `u.radar(…)` finds units, as a [turret's](blocks-and-sensors.md#turrets-and-radar) does.

## Functions for units

A function can take the bound unit as an argument, and command it:

```mist
func deliver(u: Unit, to: Building) {
    let x = to.sensor(@x);
    let y = to.sensor(@y);
    u.approach(x, y, 2);
    if u.within(x, y, 3) then { u.drop_item(to, u.sensor(@totalItems)); }
}

link chest = container1;

ubind @mono as u { deliver(u, chest); }
```

Such a function can only be called in a `ubind` block, with its unit, and can't bind another one itself.

`sensor` is different: it works on any `Unit`, bound or not.

## Several units, several jobs

`ubind` goes round all units of a type, including those that other processors use. A flag on each unit tells them apart:

```mist
const GUARD = 41;

link post = duo1;

ubind @dagger as u {
    let flag = u.sensor(@flag);
    if flag == 0 then { u.set_flag(GUARD); }
    if flag == GUARD then {
        u.approach(post.sensor(@x), post.sensor(@y), 6);
    }
}
```

To keep one particular unit, hold it in a variable and check that it is still alive:

```mist
let mut mine: Unit = null;
while true do {
    if mine == null or mine.sensor(@dead) then {
        ubind @flare as u { mine = u; }
    } else {
        ubind mine as u { u.move(@thisx, @thisy); }
    }
}
```

`release` after the name, `ubind @poly as u release { … }`, gives the unit back when the block ends. Without it, the unit goes back to its own behavior 10 seconds after its last command.
