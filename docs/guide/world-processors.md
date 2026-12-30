# World processors

Scripting a map. Before: [Several processors](several-processors.md). Next: [Performance and limits](performance.md).

A **world processor** is a block of the map editor. It can do what ordinary processors can't: change blocks and rules, make units, show messages, move the camera. `processors { main: world }` makes these operations available:

```mist
processors { main: world }

// Two daggers at every core of crux, every 30 seconds.
for core in cores_of(@crux) {
    for k in 0..2 {
        spawn_unit(@dagger, core.sensor(@x) + k, core.sensor(@y), 90, @crux, true);
    }
}
show_message(MessageKind::Announce, "[scarlet]Attack!", 3);
wait(30);
```

Without that line, using one is an error, as any other processor would skip it in silence.

## What there is

| | Such as |
|---|---|
| Blocks of the map | `get_block`, `set_block`, `set_floor`, `set_ore` |
| Units and bullets | `spawn_unit`, `spawn_bullet`, `apply_status` |
| Finding | `units_of`, `cores_of`, `buildings_of`, `find_units`, `find_buildings`, `count_units` |
| Changing anything | `u.set_prop(@health, 100)`, `b.set_prop(@team, @crux)` |
| Rules and waves | `set_rule`, `switch_rule`, `set_team_rule`, `ban`, `next_wave`, `set_weather` |
| Text and camera | `show_message`, `print_locale`, `pan_camera`, `zoom_camera` |
| Effects and sound | `show_effect`, `explode`, `play_sound`, `play_music` |
| Markers | `Marker::new`, `m.set_text`, `m.set_position`, … |
| Flags | `get_flag`, `set_flag`: shared with the objectives of the map |

The [reference](../MINDUSTRY.md#25-world-processors) has every operation with its arguments.

## Do something once

A flag remembers that something has happened, over all passes and processors:

```mist
processors { main: world }

if not get_flag("welcomed") {
    show_message(MessageKind::Mission, "Hold out for [accent]30[] waves!", 5);
    set_flag("welcomed", true);
}

if @waveNumber >= 30 and not get_flag("rewarded") {
    for player in players_of(@sharded) {
        apply_status(player, @status-overdrive, 60);
    }
    set_flag("rewarded", true);
}
```

## Units and buildings

A `for` loop goes over a team's own: `units_of(team)`, `players_of(team)`, `cores_of(team)` and `buildings_of(team)`. `units_of(@crux, @dagger)` and `buildings_of(@crux, @router)` take only one kind.

`find_units` and `find_buildings` search a circle, `find_units_in` and `find_buildings_in` a rectangle:

```mist
processors { main: world }

// A swamp that slows whoever walks in.
for u in find_units(null, 50, 50, 8) {
    if not u.sensor(@flying) { apply_status(u, @status-muddy, 2); }
}
wait(1);
```

`null` as the team finds every team's units. Outside of a loop, `find_units(…)` is how many there are.

The processor keeps one list of what it found, so a loop over a search can't have another search in it. Units die while a loop runs, above all if it waits: one may be missed, or be `null`.

## Mark a place

`Marker::new` puts a marker on the map, with a number of your choice. Keep it to change it later. `Marker::get(1)` is the marker with number 1, which an earlier pass may have made:

```mist
processors { main: world }

if not get_flag("marked") {
    let goal = Marker::new(MarkerKind::ShapeText, 1, 50, 50);
    goal.set_radius(4);
    goal.set_color(pack_color(1, 0.8, 0.2, 1));
    set_flag("marked", true);
}
Marker::get(1).set_text(f"Defend this for {30 - @waveNumber} waves");
wait(1);
```

## Good to know

- `set_rate(n)` changes how many instructions the processor runs in a tick, from 1 to 1,000. It starts at 8.
- `show_message` waits until no other message is in the way; `try_show_message` tells whether it could show its text.
- `print_locale(name)` prints a text of the map in the player's language. It can be a part of a text, as `print_char` can: [Displays and text](displays-and-text.md#text-in-a-drawing).
- In a multiplayer game, a world processor runs on the server and on each client. `sync(name)` sends an exposed variable from the server to all of them, and `@server`, `@client` and `@clientTeam` tell where the program runs.
- A world processor has no [helpers](several-processors.md#one-program-on-several-processors): `processors` can't name another beside it.
