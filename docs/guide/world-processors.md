# World processors

Scripting a map. Before: [Several processors](several-processors.md). Next: [Performance and limits](performance.md).

A **world processor** is a block of the map editor. It can do what ordinary processors can't: change blocks and rules, make units, show messages, move the camera. `processors { main: world }` makes these operations available:

```mist
processors { main: world }

// Two daggers at every core of crux, every 30 seconds.
for i in 0..count_cores(@crux) {
    let core = fetch_core(@crux, i);
    for k in 0..2 {
        spawn_unit(@dagger, core.sensor(@x) + k, core.sensor(@y), 90, @crux, true);
    }
}
print("[scarlet]Attack!");
show_message(MessageKind::Announce, 3);
wait(30);
```

Without that line, using one is an error, as any other processor would skip it in silence.

## What there is

| | Such as |
|---|---|
| Blocks of the map | `get_block`, `set_block`, `set_floor`, `set_ore` |
| Units and bullets | `spawn_unit`, `spawn_bullet`, `apply_status` |
| Finding | `fetch_unit`, `fetch_core`, `count_units`, `find_units`, `find_buildings` |
| Changing anything | `u.set_prop(@health, 100)`, `b.set_prop(@team, @crux)` |
| Rules and waves | `set_rule`, `switch_rule`, `set_team_rule`, `ban`, `next_wave`, `set_weather` |
| Text and camera | `show_message`, `print_locale`, `pan_camera`, `zoom_camera` |
| Effects and sound | `show_effect`, `explode`, `play_sound`, `play_music` |
| Markers | `make_marker`, `set_marker_text`, `set_marker_position`, … |
| Flags | `get_flag`, `set_flag`: shared with the objectives of the map |

The [reference](../MINDUSTRY.md#25-world-processors) has every operation with its arguments.

## Do something once

A flag remembers that something has happened, over all passes and processors:

```mist
processors { main: world }

if not get_flag("welcomed") {
    print("Hold out for [accent]30[] waves!");
    show_message(MessageKind::Mission, 5);
    set_flag("welcomed", true);
}

if @waveNumber >= 30 and not get_flag("rewarded") {
    for i in 0..count_players(@sharded) {
        let player = fetch_player(@sharded, i);
        apply_status(player, @status-overdrive, 60);
    }
    set_flag("rewarded", true);
}
```

## Find units in an area

`find_units` counts the units in a circle, and `found_unit(i)` gives each. Both `find_…` operations fill the same list, so finish with one before you use the next.

```mist
processors { main: world }

// A swamp that slows whoever walks in.
for i in 0..find_units(null, 50, 50, 8) {
    let u = found_unit(i);
    if not u.sensor(@flying) { apply_status(u, @status-muddy, 2); }
}
wait(1);
```

`null` as the team finds every team's units.

## Good to know

- `set_rate(n)` changes how many instructions the processor runs in a tick, from 1 to 1,000. It starts at 8.
- `show_message` waits until no other message is in the way; `try_show_message` tells whether it could.
- In a multiplayer game, a world processor runs on the server and on each client. `sync(name)` sends an exposed variable from the server to all of them, and `@server`, `@client` and `@clientTeam` tell where the program runs.
- A world processor has no [helpers](several-processors.md#one-program-on-several-processors): `processors` can't name another beside it.
