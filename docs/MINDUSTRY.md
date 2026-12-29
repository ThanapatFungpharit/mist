# Mist and the game

This document specifies what a program can do in the game: linked blocks, sensors, buildings, units, displays, memory, other processors (§2.4) and world processors (§2.5). To learn it by example, start with [Blocks and sensors](guide/blocks-and-sensors.md) in the guide.

Two ideas shape it: **an operation is a method of the type it acts on**, and **linked blocks are declared**. §1 to §4 are the reference, §5 says how it works in the compiler and what it was checked against, and §7 lists the decisions, `W1` to `W10`.

---

## 1. Linked blocks

**Decision W1: `link name = block;` declares a linked block.**

```mist
link msg = message1;
link core = shard1;
link screen = display1;
```

- A link is a top-level declaration, like a function. It binds `name`, of type `Building`, to the block the processor has linked under the MLOG name `block`. The block name is an identifier ending in digits (`message1`, `cell2`). The game makes it from the last part of the block's name, without `large`, and the lowest free number: `reactor1` for a `thorium-reactor`, `display1` for either logic display, `processor1` for any processor, and `shard1` for a `core-shard`. Nothing checks that such a block is linked: MLOG skips what acts on a name it doesn't know.
- Links are **visible everywhere**, inside functions too, unlike top-level `let` bindings (SEMANTICS S2): they name the processor's hardware, which doesn't change while the program runs.
- A link is a constant: it can't be assigned or borrowed mutably, and it costs nothing to use. Code generation writes the block name itself wherever the link is used.
- Two links can't name the same block, and a block named by a link can't also be given to `--memory` or `--stack`: arrays or the stack would overwrite what the program reads and writes there.

---

## 2. Methods and functions

**Decision W2: an operation is a method of the type it acts on; one with nothing to act on is a function.**

Every operation compiles to the MLOG instruction it names, so its cost stays visible: one instruction each. A unit operation acts on the unit its `ubind` block bound (§4). The arguments' types are checked as for any call.

**Decision W8: names say what the operation does.** An operation keeps MLOG's word where that word is clear, but it is written in `snake_case`, starts with its verb, and is not abbreviated: `take_item`, not `itemTake`; `drop_payload`, not `payDrop`. One action has one name on every type (`aim`), a setter says so (`set_enabled`, `set_flag`), and a choice an argument would hide is a separate method (`take_unit`, `take_building`) or an enum (`Pick`). Using a name from before this rule is an error that gives the new one: `a Building has no method 'printflush'; it is now 'print_flush'`.

### 2.1 Buildings (`Building`)

| Method                                   | MLOG                                  | Returns    |
|------------------------------------------|---------------------------------------|------------|
| `b.sensor(@p)`                           | `sensor r b @p`                       | §3         |
| `b.print_flush()`                        | `printflush b`                        | `()`       |
| `b.draw_flush()`                         | `drawflush b`                         | `()`       |
| `b.set_enabled(on: bool)`                | `control enabled b on`                | `()`       |
| `b.aim(x: number, y: number, fire: bool)` | `control shoot b x y fire`           | `()`       |
| `b.aim_unit(t: Unit, fire: bool)`        | `control shootp b t fire`             | `()`       |
| `b.configure(c)`                         | `control config b c`                  | `()`       |
| `b.set_color(color: number)`             | `control color b color`               | `()`       |
| `b.config_item()`, `b.config_liquid()`, `b.config_unit()`, `b.config_block()` | `sensor r b @config` | `Item`, `Liquid`, `UnitType`, `Block` |
| `b.ammo_item()`, `b.ammo_liquid()`       | `sensor r b @currentAmmoType`         | `Item`, `Liquid` |
| `b.payload_unit()`, `b.payload_block()`  | `sensor r b @payloadType`             | `UnitType`, `Block` |
| `b.read(i: number)`                      | `read r b i`                          | `number`   |
| `b.write(i: number, v: number)`          | `write v b i`                         | `()`       |
| `b.read_var(name: str)`                  | `read r b name`                       | `number`   |
| `b.write_var(name: str, v: number)`      | `write v b name`                      | `()`       |
| `b.radar(f1, f2, f3: UnitFilter, pick: Pick)` | `radar f1 f2 f3 sort b order r`  | `Unit`     |

`aim` points the turret at a position and `aim_unit` at a unit; either shoots only while `fire` is true. `set_enabled(false)` turns a building off.

`configure` takes an `Item`, a `Liquid`, a `UnitType`, a `Block` or a `Building`, whichever the building is set to, and `null` clears it: `sorter.configure(@lead)`, `factory.configure(@dagger)`. `set_color` colors an illuminator (§2.3).

What a building is set to, its ammo and what it carries can be one of several kinds of content, and a Mist value has one type. So there is a method for each type, all of them the same `sensor`. The method says what the program expects, and the game doesn't check it: `config_item` of a unit factory gives a kind of unit, which no `Item` is equal to. Nothing set, no ammo or no payload is `null`.

`read` and `write` reach a memory block's numbers by address. `read_var` and `write_var` reach another processor's variables by name: a processor's variables can only be reached by name (DOCS §5.5), which is confirmed in game for other processors too (§5.2). They carry numbers only; a remote processor (W7, §2.4) gives typed access by name to the variables it declares.

### 2.2 Units (`Unit`)

| Method                                         | MLOG (`u` bound by its block, §4)              | Returns |
|------------------------------------------------|------------------------------------------------|---------|
| `u.sensor(@p)`                                 | `sensor r u @p` (any unit, bound or not)        | §3      |
| `u.move(x, y)`                                 | `ucontrol move x y`                            | `()`    |
| `u.approach(x, y, radius)`                     | `ucontrol approach x y radius`                 | `()`    |
| `u.pathfind(x, y)`                             | `ucontrol pathfind x y`                        | `()`    |
| `u.auto_pathfind()`                            | `ucontrol autoPathfind`                        | `()`    |
| `u.stop()` / `u.idle()`                        | `ucontrol stop` / `ucontrol idle`              | `()`    |
| `u.boost(on: bool)`                            | `ucontrol boost on`                            | `()`    |
| `u.aim(x, y, fire: bool)`                      | `ucontrol target x y fire`                     | `()`    |
| `u.aim_unit(t: Unit, fire: bool)`              | `ucontrol targetp t fire`                      | `()`    |
| `u.drop_item(to: Building, amount)`            | `ucontrol itemDrop to amount`                  | `()`    |
| `u.take_item(from: Building, item: Item, amount)` | `ucontrol itemTake from item amount`        | `()`    |
| `u.clear_item()`                               | `ucontrol itemDrop @air 0`                     | `()`    |
| `u.drop_payload()`                             | `ucontrol payDrop`                             | `()`    |
| `u.enter_payload()`                            | `ucontrol payEnter`                            | `()`    |
| `u.payload_unit()`, `u.payload_block()`        | `sensor r u @payloadType`                      | `UnitType`, `Block` |
| `u.take_unit()` / `u.take_building()`          | `ucontrol payTake 1` / `ucontrol payTake 0` | `()` |
| `u.mine(x, y)`                                 | `ucontrol mine x y`                            | `()`    |
| `u.set_flag(v: number)`                        | `ucontrol flag v`                              | `()`    |
| `u.unbind()`                                   | `ucontrol unbind`                              | `()`    |
| `u.within(x, y, radius)`                       | `ucontrol within x y radius r`                 | `bool`  |
| `u.radar(f1, f2, f3: UnitFilter, pick: Pick)`  | `uradar f1 f2 f3 sort 0 order r`               | `Unit`  |
| `u.locate_building(g: BlockGroup, enemy: bool)`         | `ulocate building g enemy @copper x y found b` | `Spot` |
| `u.locate_ore(ore: Item)`                      | `ulocate ore core true ore x y found b`        | `Spot`  |
| `u.locate_damaged()`                           | `ulocate damaged core true @copper x y found b` | `Spot` |
| `u.locate_spawn()`                             | `ulocate spawn core true @copper x y found b`  | `Spot`  |
| `u.get_block(x, y)`                            | `set r null`, `ucontrol getBlock x y r b floor` (§5.4) | `Block` |
| `u.get_building(x, y)`                         | `set r null`, `ucontrol getBlock x y type r floor` (§5.4) | `Building` |
| `u.get_floor(x, y)`                            | `set r null`, `ucontrol getBlock x y r2 b r` (§5.4) | `Block` |
| `u.build(x, y, block: Block, rotation)`        | `ucontrol build x y block rotation 0`          | `()`    |
| `u.build_with(x, y, block: Block, rotation, config)` | `ucontrol build x y block rotation config` | `()`   |
| `u.deconstruct(x, y)`                          | `ucontrol deconstruct x y`                     | `()`    |

`aim` and `aim_unit` are as for a building (§2.1). `stop` ends moving, mining and building; `idle` only leaves the unit where it is, and it goes on mining or building. `take_unit` picks up a unit on the ground below, `take_building` the building below, and `enter_payload` goes into the building below. `auto_pathfind` moves the unit towards the enemy's core, as a wave's units go. `clear_item` throws away what the unit carries. `build_with` also sets what is built, to what `configure` takes (§2.1).

`number` parameters are left untyped above. What a search finds is a predeclared struct, `struct Spot { found: bool, x: number, y: number, building: Building }`, with the position in tiles. `found` is false when nothing was found, and the other fields then mean nothing: test it first. `ulocate` searches the whole map and gives the position of what it finds at any distance. It gives `building` at any distance too when it is on the processor's team, as what `locate_damaged` finds always is, but another team's only near the unit (§5.3): it is `null` until then. For `locate_ore`, `building` is what is built on the ore, by the same rule, or `null`. `locate_spawn` finds a ground spawn or an enemy's core. `get_building`, `get_block`, `get_floor`, `build`, `build_with` and `deconstruct` work only near the unit, as in the game. `get_floor` gives the ore there, such as the block `ore-copper`, or else the floor. Those blocks have no constants: the way to tell them is by `sensor(@name)`.

Every unit method except `sensor`, `payload_unit` and `payload_block` acts on the bound unit (§4), so even `within`, `radar` and `locate_building` count as **writing** the world: optimization must neither remove nor reorder them.

### 2.3 Functions

| Function                                 | MLOG                          | Returns |
|------------------------------------------|-------------------------------|---------|
| `get_link(i: number)`                    | `getlink r i`                 | `Building` |
| `wait(seconds: number)`                  | `wait seconds`                | `()`    |
| `stop()`                                 | `stop`                        | never   |
| `print_char(c)`                          | `printchar c`                 | `()`    |
| `lookup_item(i)`, `lookup_liquid(i)`, `lookup_unit(i)`, `lookup_block(i)`, `lookup_team(i)` | `lookup item r i` and so on | `Item`, `Liquid`, `UnitType`, `Block`, `Team` |
| `pack_color(r, g, b, a)`                 | `packcolor r r g b a`         | `number` |
| `unpack_color(color)`                    | `unpackcolor r g b a color`   | `Rgba`  |
| `draw_clear(r, g, b)`                    | `draw clear r g b`            | `()`    |
| `draw_color(r, g, b, a)`                 | `draw color r g b a`          | `()`    |
| `draw_color_packed(color)`               | `draw col color`              | `()`    |
| `draw_stroke(width)`                     | `draw stroke width`           | `()`    |
| `draw_line(x, y, x2, y2)`                | `draw line x y x2 y2`         | `()`    |
| `draw_rect(x, y, w, h)`                  | `draw rect x y w h` (filled)  | `()`    |
| `draw_rect_outline(x, y, w, h)`          | `draw lineRect x y w h`       | `()`    |
| `draw_poly(x, y, sides, radius, angle)`  | `draw poly x y sides radius angle` | `()` |
| `draw_poly_outline(x, y, sides, radius, angle)` | `draw linePoly x y sides radius angle` | `()` |
| `draw_triangle(x, y, x2, y2, x3, y3)`    | `draw triangle x y x2 y2 x3 y3` | `()`  |
| `draw_image(x, y, image, size, angle)`   | `draw image x y image size angle` | `()` |
| `draw_print(x, y, align: TextAlign)`     | `draw print x y @align`       | `()`    |
| `draw_translate(x, y)`, `draw_scale(x, y)` | `draw translate x y`, `draw scale x y` | `()` |
| `draw_rotate(angle)`                     | `draw rotate 0 0 angle`       | `()`    |
| `draw_reset()`                           | `draw reset`                  | `()`    |

Drawing commands go to the processor's one draw buffer, not to a display; `screen.draw_flush()` sends the buffer to a display. So they are functions, not methods of a display. Parameters without a type are `number`s.

- **Pictures.** `draw_image` draws the icon of an `Item`, a `Liquid`, a `UnitType` or a `Block`, or what another display, a `Building`, shows.
- **Text.** `draw_print` draws the text buffer, what `print` added to it since it was last emptied, and empties it. `TextAlign` says which point of the text is at the position: `Center`, `Top`, `Bottom`, `Left`, `Right`, `TopLeft`, `TopRight`, `BottomLeft` or `BottomRight`. Each character takes one of the draw buffer's 256 commands. A server without a screen draws nothing, and leaves the text in the buffer.
- **Moving the origin.** `draw_translate`, `draw_scale` and `draw_rotate` change how everything drawn after them is placed, each on top of the ones before, until `draw_reset`. They stay in force on the display from one `draw_flush` to the next.

**Colors.** A color can be one number, as `sensor(@color)` gives and `set_color` and `draw_color_packed` take. `pack_color` makes one of its red, green, blue and opacity, each from 0 to 1 (`draw_color` takes 0 to 255), and `unpack_color` takes it apart, into the predeclared `struct Rgba { r: number, g: number, b: number, a: number }`. Of constants, it is a literal such as `%ff0000ff`, which costs nothing, and it can be the value of a `const`. As a number a color is smaller than 10⁻³⁰⁰, so `==` holds for any two colors: compare what `unpack_color` gives.

**Characters.** `print_char` prints the character with a code, `print_char(65)` an `A`, or the icon of an `Item`, a `Liquid`, a `UnitType` or a `Block`.

**Content by index.** `lookup_item(i)` is the item with index `i`, from 0 to `@itemCount - 1`, and `null` outside that, so a loop can go over all of them; `sensor(@id)` gives the index (§3). `i` is truncated. Teams go from 0 to 255.

**`stop()`** ends the program for good: unlike the end of the program, after which it starts over. Its type is that of `return` (SEMANTICS §3.3), so nothing after it runs and it fits where a value is due.

### 2.4 Processor communication

MLOG's `read` and `write` reach another processor's variables by name: `write v processor2 "job"` sets its variable `job`, and `read r processor2 "job"` reads it. Each processor runs on its own, so this is how programs on several processors work together, and how a program larger than one processor's 1,000 instructions can be spread over several, or run faster on several at once (CALLS.md C7, C8).

**Decision W6: `expose name: T;` declares a variable other processors read and write.**

```mist
expose job: number;
expose ready: bool;

func take() -> number {
    let j = job;
    job = 0;
    j
}
```

- An exposed variable is a top-level declaration, like a link. It is the processor's MLOG variable `name`, written under that name, which another processor reaches with `read` and `write`. Like a link, it is visible everywhere, inside functions too (S2 is about `let`s): it is the processor's, not the entry point's.
- Every read reads the variable again, and every write writes it at once: another processor may change it between any two lines, so its value is never kept in another variable across a use. `let j = job;` takes one reading of it.
- It starts as `null`, as every MLOG variable does, and keeps its value from run to run: a top-level statement that assigns it runs on every run. A `bool` one reads as `!= 0` of what is there, so `null` is `false`, as a `bool` property is (W3).
- Its type is `number`, `bool`, `str`, a content type, `Team`, `Unit`, `Building` or one of W10's, `StatusEffect`, `Weather` and `Sound`: one variable whose value keeps its meaning whoever wrote it. Not an enum: a `match` on a variant number written by another program could jump anywhere. Not a struct or an array, which are several variables.
- Its name can't start with `_`, which the compiler's own names do (CODEGEN.md §2.2), end with a digit, which linked blocks' names do, or be a content name that `lookup` knows (`copper`), which keyed arrays use as variable names (STORAGE.md §5.3). It can't be borrowed: `&job` would copy it in and out of a call, in between which another processor may write it.

**Decision W7: `remote name = block { x: T, … }` declares a linked processor and its variables.**

```mist
remote worker = processor2 { job: number, busy: bool }

if not worker.busy {
    worker.job = 7;
}
```

- A remote is a link (W1) to the processor `block`, with a list of the variables of it this program uses, typed as exposed variables are (W6). `worker` is a `Building`, so its methods work too.
- `worker.job` is `read r processor2 "job"`, read again at each use, and `worker.job = v` is `write v processor2 "job"`. A compound assignment, `worker.job += 1`, is a read then a write: another processor may write between them. A remote variable can't be borrowed either.
- The other processor's program is compiled on its own, so nothing checks that it declares the variable or gives it the same type. A `write` to a name the other program doesn't use does nothing, and a `read` of one gives `null` (DOCS §5.5).

### 2.5 World processors

**Decision W10: `processors { main: world }` says that the program is for a world processor** (GRAMMAR.md D30), the block of the map editor, and gives it the operations and variables below. Without it, using one is an error, `only a world processor has 'explode': write 'processors { main: world }'`, since any other processor skips the line without a word. Their names are free then: any other program can have a function `ban` of its own.

```mist
processors { main: world }

// Two daggers for every core that crux has, every 30 seconds.
for i in 0..count_cores(@crux) {
    let core = fetch_core(@crux, i);
    for k in 0..2 {
        spawn_unit(@dagger, core.sensor(@x) + k, core.sensor(@y), 90, @crux, true);
    }
}
print("Attack!");
show_message(MessageKind::Announce, 3);
wait(30);
```

A parameter without a type is a `number`. `r` is the result.

| Operation | MLOG | Returns |
|---|---|---|
| `get_block(x, y)` | `getblock block r x y` | `Block` |
| `get_floor(x, y)` | `getblock floor r x y` | `Block` |
| `get_ore(x, y)` | `getblock ore r x y` | `Block` |
| `get_building(x, y)` | `getblock building r x y` | `Building` |
| `set_block(x, y, block: Block, team: Team, rotation)` | `setblock block block x y team rotation` | `()` |
| `set_floor(x, y, floor: Block)` | `setblock floor floor x y` | `()` |
| `set_ore(x, y, ore: Block)` | `setblock ore ore x y` | `()` |
| `spawn_unit(type: UnitType, x, y, rotation, team: Team, effect: bool)` | `set r null`, `spawn type x y rotation team r effect` | `Unit` |
| `spawn_bullet(source, ammo, x, y, rotation, team: Team, owner, damage, speed, life, aim_x, aim_y)` | `bullet null source ammo x y rotation team owner damage speed life aim_x aim_y` | `()` |
| `apply_status(unit: Unit, status: StatusEffect, seconds)` | `status false status unit seconds` | `()` |
| `clear_status(unit: Unit, status: StatusEffect)` | `status true status unit` | `()` |
| `weather_active(weather: Weather)` | `weathersense r weather` | `bool` |
| `set_weather(weather: Weather, on: bool)` | `weatherset weather on` | `()` |
| `spawn_wave(x, y)` | `spawnwave x y false` | `()` |
| `next_wave()` | `spawnwave 0 0 true` | `()` |
| `set_rule(rule: WorldRule, value)` | `setrule rule value` | `()` |
| `switch_rule(rule: WorldSwitch, on: bool)` | `setrule rule on` | `()` |
| `set_team_rule(rule: TeamRule, team: Team, value)` | `setrule rule value team` | `()` |
| `set_map_area(x, y, w, h)` | `setrule mapArea 0 x y w h` | `()` |
| `ban(content)` | `setrule ban content` | `()` |
| `unban(content)` | `setrule unban content` | `()` |
| `show_message(kind: MessageKind, seconds)` | `message kind seconds @wait` | `()` |
| `try_show_message(kind: MessageKind, seconds)` | `message kind seconds r` | `bool` |
| `print_locale(name: str)` | `localeprint name` | `()` |
| `pan_camera(x, y, speed)` | `cutscene pan x y speed` | `()` |
| `zoom_camera(level)` | `cutscene zoom level` | `()` |
| `shake_camera(strength, seconds)` | `cutscene shake strength seconds` | `()` |
| `end_cutscene()` | `cutscene stop` | `()` |
| `cutscene_active()` | `set r 0`, `cutscene active r` | `bool` |
| `show_hud(on: bool)` | `cutscene setHud on` | `()` |
| `hud_shown()` | `set r 0`, `cutscene getHud r` | `bool` |
| `show_effect(effect: EffectKind, x, y, size, color)` | `effect effect x y size color` | `()` |
| `show_block_fall(x, y, block: Block)` | `effect blockFall x y 0 0 block` | `()` |
| `explode(team: Team, x, y, radius, damage, air: bool, ground: bool, pierce: bool, effect: bool)` | `explosion team x y radius damage air ground pierce effect` | `()` |
| `set_rate(instructions)` | `setrate instructions` | `()` |
| `fetch_unit(team: Team, i)` | `set r null`, `fetch unit r team i` | `Unit` |
| `fetch_unit_of(team: Team, type: UnitType, i)` | `set r null`, `fetch unit r team i type` | `Unit` |
| `fetch_player(team: Team, i)` | `set r null`, `fetch player r team i` | `Unit` |
| `fetch_core(team: Team, i)` | `set r null`, `fetch core r team i` | `Building` |
| `fetch_building(team: Team, i)` | `set r null`, `fetch build r team i` | `Building` |
| `fetch_building_of(team: Team, block: Block, i)` | `set r null`, `fetch build r team i block` | `Building` |
| `count_units(team: Team)` | `set r 0`, `fetch unitCount r team` | `number` |
| `count_units_of(team: Team, type: UnitType)` | `set r 0`, `fetch unitCount r team 0 type` | `number` |
| `count_players(team: Team)` | `set r 0`, `fetch playerCount r team` | `number` |
| `count_cores(team: Team)` | `set r 0`, `fetch coreCount r team` | `number` |
| `count_buildings(team: Team)` | `set r 0`, `fetch buildCount r team` | `number` |
| `count_buildings_of(team: Team, block: Block)` | `set r 0`, `fetch buildCount r team 0 block` | `number` |
| `find_units(team: Team, x, y, radius)` | `query circle unit team x y radius`, `sensor r @queries @size` | `number` |
| `find_units_in(team: Team, x, y, w, h)` | `query rect unit team x y w h`, `sensor r @queries @size` | `number` |
| `found_unit(i)` | `read r @queries i` | `Unit` |
| `find_buildings(team: Team, x, y, radius)` | `query circle building team x y radius`, `sensor r @queries @size` | `number` |
| `find_buildings_in(team: Team, x, y, w, h)` | `query rect building team x y w h`, `sensor r @queries @size` | `number` |
| `found_building(i)` | `read r @queries i` | `Building` |
| `get_flag(name: str)` | `getflag r name` | `bool` |
| `set_flag(name: str, on: bool)` | `setflag name on` | `()` |
| `b.set_prop(@p, v)` | `setprop @p b v` | `()` |
| `u.set_prop(@p, v)` | `setprop @p u v` | `()` |
| `play_sound(sound: Sound, volume, pitch, pan)` | `playsound false sound volume pitch pan` | `()` |
| `play_sound_at(sound: Sound, x, y, volume, pitch)` | `playsound true sound volume pitch 0 x y` | `()` |
| `play_music(name: str)` | `playmusic name true` | `()` |
| `stop_music()` | `playmusic null true` | `()` |
| `sync(variable)` | `sync name` | `()` |
| `send_to_clients(channel: str, value, reliable: bool)` | `clientdata channel value reliable` | `()` |
| `make_marker(kind: MarkerKind, id, x, y)` | `makemarker kind id x y true` | `()` |
| `remove_marker(id)` | `setmarker remove id` | `()` |
| `set_marker_position(id, x, y)` | `setmarker pos id x y` | `()` |
| `set_marker_end(id, x, y)` | `setmarker endPos id x y` | `()` |
| `set_marker_text(id)` | `setmarker flushText id false` | `()` |
| `set_marker_locale(id)` | `setmarker flushText id true` | `()` |
| `set_marker_color(id, color)` | `setmarker color id color` | `()` |
| `set_marker_radius(id, radius)` | `setmarker radius id radius` | `()` |
| `set_marker_stroke(id, width)` | `setmarker stroke id width` | `()` |
| `set_marker_outline(id, on: bool)` | `setmarker outline id on` | `()` |
| `set_marker_rotation(id, angle)` | `setmarker rotation id angle` | `()` |
| `set_marker_shape(id, sides, fill: bool, outline: bool)` | `setmarker shape id sides fill outline` | `()` |
| `set_marker_arc(id, start, end)` | `setmarker arc id start end` | `()` |
| `set_marker_font_size(id, size)` | `setmarker fontSize id size` | `()` |
| `set_marker_text_height(id, height)` | `setmarker textHeight id height` | `()` |
| `set_marker_text_align(id, align: TextAlign)` | `setmarker textAlign id @align` | `()` |
| `set_marker_line_align(id, align: TextAlign)` | `setmarker lineAlign id @align` | `()` |
| `set_marker_label(id, background: bool, outline: bool)` | `setmarker labelFlags id background outline` | `()` |
| `set_marker_texture(id, image)` | `setmarker texture id false image` | `()` |
| `set_marker_size(id, w, h)` | `setmarker textureSize id w h` | `()` |
| `set_marker_layer(id, layer)` | `setmarker drawLayer id layer` | `()` |
| `show_marker(id, on: bool)` | `setmarker world id on` | `()` |
| `show_marker_on_minimap(id, on: bool)` | `setmarker minimap id on` | `()` |
| `set_marker_light(id, on: bool)` | `setmarker light id on` | `()` |
| `set_marker_autoscale(id, on: bool)` | `setmarker autoscale id on` | `()` |
| `set_quad_position(id, corner, x, y)` | `setmarker posi id corner x y` | `()` |
| `set_quad_texture(id, corner, u, v)` | `setmarker uvi id corner u v` | `()` |
| `set_quad_color(id, corner, color)` | `setmarker colori id corner color` | `()` |

- **Results.** `fetch` does nothing for a team that is `null`, `spawn` for one that can have no more units, and `cutscene active` on a server without a screen, and each leaves its result as it was. So the result is set first, to `null` or `0`; that line is left out where the team is a constant, such as `@crux`.
- **Teams, status effects, weather and sounds** are constants: `@crux`, `@status-wet` (`StatusEffect`), `@rain` (`Weather`), `@sfx-shoot` (`Sound`). They are values like items, and can be `null`. `lookup_team(i)` gives a team by its id.
- **Rules.** `set_rule` takes the rules that are numbers (`WorldRule`: `CurrentWaveTime`, `Wave`, `WaveSpacing`, `EnemyCoreBuildRadius`, `DropZoneRadius`, `UnitCap`, `AmbientLight`, `SolarMultiplier`, `DragMultiplier`, `MusicVolume`), `switch_rule` those that are on or off (`WorldSwitch`: `WaveTimer`, `Waves`, `WaveSending`, `AttackMode`, `Lighting`, `CanGameOver`, `UnitLight`, `PauseDisabled`), and `set_team_rule` those of one team (`TeamRule`: `BuildSpeed`, `UnitHealth`, `UnitBuildSpeed`, `UnitMineSpeed`, `UnitCost`, `UnitDamage`, `BlockHealth`, `BlockDamage`, `RtsMinWeight`, `RtsMinSquad`).
- **Messages** show what was printed, as `print_flush` does. `show_message` waits until nothing is in the way; `try_show_message` tells whether it showed the text, which stays in the buffer if not.
- **`fetch_unit_of(team, null, i)`**, and the other operations that end in `_of`, count every type.
- **Finding.** `find_units` and `find_buildings` fill one list, which the next of either empties: `for i in 0..find_units(@crux, x, y, 10) { let u = found_unit(i); … }`. With `null` as the team they find every team's.
- **`set_prop`** changes `@health`, `@team`, `@totalPower` or an amount of an item or liquid of a building, and `@health`, `@shield`, `@armor`, `@x`, `@y`, `@velocityX`, `@velocityY`, `@rotation`, `@speed`, `@flag`, `@team`, `@payloadType` or an amount of an item of a unit. It needs no `ubind`: `@payloadType` with a unit type or a block adds one, and `null` drops the last.
- **`sync(name)`** takes an exposed variable (W6), not a value: the program runs in each player's game, and this gives them all the server's value.
- **Kinds** are named as in the game, `EffectKind::SmokeSquareBig` for `smokeSquareBig`, and must be written in the call, as those of W4:
  - `MessageKind`: `Announce`, `Notify`, `Toast`, `Mission`.
  - `MarkerKind`: `ShapeText`, `Point`, `Shape`, `Text`, `Line`, `Texture`, `Quad`, `Light`.
  - `EffectKind`: `Warn`, `Cross`, `PlaceBlock`, `PlaceBlockSpark`, `BreakBlock`, `Spawn`, `Trail`, `BreakProp`, `SmokeCloud`, `Vapor`, `Hit`, `HitSquare`, `ShootSmall`, `ShootBig`, `SmokeSmall`, `SmokeBig`, `SmokeColor`, `SmokeSquare`, `SmokeSquareBig`, `Spark`, `SparkBig`, `SparkShoot`, `SparkShootBig`, `Drill`, `DrillBig`, `LightBlock`, `Explosion`, `SmokePuff`, `SparkExplosion`, `CrossExplosion`, `Wave`, `Bubble`.
- **Variables**: `@server`, `@client`, `@clientMobile` and `@clientMusicPlaying` (`bool`), `@clientTeam` (a `number`, the team's id), `@clientName`, `@clientLocale` and `@clientCurrentMusic` (`str`) and `@clientUnit` (`Unit`) differ from player to player.
- **Processors**: a world processor runs up to 1,000 instructions a tick (`set_rate`) and has no helpers: `processors` can't declare another beside it.
- What is here is build 160.8's. An older game lacks some of it and skips those lines.

---

## 3. Sensing

**Decision W3: what `sensor` takes sets its type.** The argument of `sensor` is a **property** constant, whose type is fixed, or any `Item`, `Liquid`, `UnitType` or `Block`, constant or not, which gives the amount held, a `number`: `core.sensor(kind)`. Of a `null`, it gives `null`.

| Property                                                     | Type        |
|--------------------------------------------------------------|-------------|
| `@totalItems`, `@totalLiquids`, `@totalPower`, `@itemCapacity`, `@liquidCapacity`, `@powerCapacity`, `@powerNetStored`, `@powerNetCapacity`, `@powerNetIn`, `@powerNetOut`, `@ammo`, `@ammoCapacity`, `@health`, `@maxHealth`, `@heat`, `@efficiency`, `@progress`, `@timescale`, `@rotation`, `@x`, `@y`, `@shootX`, `@shootY`, `@size`, `@range`, `@mineX`, `@mineY`, `@flag`, `@speed`, `@payloadCount`, `@totalPayload`, `@payloadCapacity`, `@shield`, `@armor`, `@velocityX`, `@velocityY`, `@buildX`, `@buildY`, `@memoryCapacity`, `@displayWidth`, `@displayHeight`, `@bufferSize`, `@operations`, `@maxUnits`, `@color`, `@selectedRotation`, `@pingX`, `@pingY`, `@bulletTime`, `@bulletLifetime`, `@cameraX`, `@cameraY`, `@cameraWidth`, `@cameraHeight` | `number` |
| `@dead`, `@shooting`, `@boosting`, `@mining`, `@enabled`, `@controlled`, `@flying`, `@solid` | `bool` |
| `@firstItem`                                                 | `Item`      |
| `@selectedBlock`                                             | `Block`     |
| `@controller`, `@building`, `@breaking`                      | `Building`  |
| `@team`                                                      | `Team`      |
| `@name`                                                      | `str`: the player controlling a unit, otherwise `null` |
| `@pingText`                                                  | `str`: the text of a unit's player's ping, otherwise `null` |
| `@type`                                                      | `Block` for a building, `UnitType` for a unit |

The four `@camera` properties give what a unit's player sees. Only a world processor senses them (W10).

A `bool` property reads MLOG's 1 or 0, which is how `bool` is encoded (IR.md I2), but sensing a `null` unit or building gives `null`, and a `bool` must be true or false. So a `bool` `sensor` is followed by `op notEqual r r 0`, which makes `null` false. Properties are constants of their own type, `Property`, usable only as `sensor`'s argument.

**`@team` takes two more lines.** `sensor r b @team` gives the team's **id**, a number, and `jump` and `op` compare a number with an object such as `@crux` as if the object were 1: the test would be true for id 1, `@sharded`, whatever the constant. So the id becomes a `Team` with `lookup team t r`, then `select r strictEqual r null null t`, since `null`, of a `null` unit or building, would look up id 0, `@derelict`. Compared with a team constant other than `@derelict`, the id itself is compared with the constant's (OPTIMIZE.md O9): `b.sensor(@team) == @crux` is `sensor`, then one test `equal r 2`, with no `lookup`.

**Sensing where a building is, twice, costs once.** Its `@x`, `@y`, `@type`, `@size`, `@maxHealth`, `@liquidCapacity` and `@powerCapacity` are read again only after a loop, a call or a `wait` (OPTIMIZE.md O25). Everything else is read each time it is written.

**`@name` is nearly always `null`.** The game gives a name only for a unit a player controls. A building's kind is its `@type`.

**`@controller`** is the processor that controls a unit. The game gives the unit itself when no processor does, and `null` for a dead unit, so test it with `== @this`.

**Decision W9: content has properties too.** `@router.sensor(@size)`, or `kind.sensor(@health)` for a `UnitType` in a variable, reads what every such thing has. It never changes, so the optimizer may merge or move the `sensor`. Each type has properties of its own, and any other is an error:

| Type | Properties |
|------|------------|
| `Item`, `Liquid`, `Team` | `@id`, `@name`, `@color` |
| `UnitType` | `@id`, `@name`, `@size`, `@health`, `@maxHealth`, `@armor`, `@itemCapacity`, `@payloadCapacity`, `@range`, `@speed`, `@flying` |
| `Block` | `@id`, `@name`, `@color`, `@size`, `@health`, `@maxHealth`, `@armor`, `@itemCapacity`, `@liquidCapacity`, `@powerCapacity`, `@solid` |

Their types are those of the table above. `@id` is the index that `lookup_item` and the like take (§2.3); only content has one. `@name` is the name after the `@`, such as `copper`. A `Block` also takes an `Item`: how many of it the block costs to build, `@router.sensor(@copper)`.

**Decision W4: built-in enums for radar and locate.** `UnitFilter` (`Any`, `Enemy`, `Ally`, `Player`, `Attacker`, `Flying`, `Boss`, `Ground`), `Pick` and `BlockGroup` (`Core`, `Storage`, `Generator`, `Turret`, `Factory`, `Repair`, `Battery`, `Reactor`, `Drill`, `Shield`) are predeclared enums, as is `TextAlign` (§2.3). Their arguments must be constant variants, which code generation writes as MLOG's keywords (`enemy`, `core`).

A radar finds the units that pass all three filters and gives the one `pick` names. `Pick` is MLOG's sort and order in one, because the order alone misleads: the game sorts by the *negated* distance, so order 1 gives the nearest unit, but the one with the most health.

| `Pick` | MLOG sort and order |
|--------|---------------------|
| `Nearest`, `Farthest` | `distance` 1, 0 |
| `HighestHealth`, `LowestHealth` | `health` 1, 0 |
| `HighestShield`, `LowestShield` | `shield` 1, 0 |
| `HighestArmor`, `LowestArmor` | `armor` 1, 0 |
| `HighestMaxHealth`, `LowestMaxHealth` | `maxHealth` 1, 0 |

---

## 4. Binding units

**Decision W5: a unit is bound for a block.** MLOG's unit instructions act on the one unit bound to the processor (DOCS §6.4). Binding is a block, so where a unit is bound can be read from the source:

```
ubind @poly as u release {    // `release`, optional: unbind when the block ends
    u.move(tx, ty);
} else {                      // optional: runs when no unit was bound
    print("no poly");
}
u.move(tx, ty);               // error: 'u' is out of scope
```

- The target is a `UnitType`, which binds the next unit of that type, or a `Unit` value, such as one from `radar`, which binds that unit (§5.2).
- `ubind` is MLOG's `ubind`, then one `jump` to the `else` (or past the block) when `@unit` is `null`. The body runs only with a unit bound.
- `release` adds `ucontrol unbind` where the body ends, and before every `return`, `break` or `continue` that leaves the block. Without it the unit stays bound to the processor, as MLOG leaves it, but the name `u` ends with the block.
- A method that controls a unit (every `Unit` method but `sensor`, `payload_unit` and `payload_block`) is allowed only on the innermost block's `u`. A copy (`let v = u; v.stop();`) is an error: `u` is the only name for the bound unit.
- A function may control a `Unit` parameter, as in `func go_to(u: Unit, x: number, y: number)`. It is then called only inside a block, with that block's `u`, or from another function that passes its own such parameter. A function that controls a parameter cannot have a `ubind` block itself, directly or through a call.
- Inside a block, nothing may bind another unit: a nested `ubind` block, or a call to a function that has one, directly or through a call, is an error.

Inside its block, `u` is `@unit` in the generated code: no `set u @unit`, and no `ubind` before a method. A unit argument a function only controls is never read, so its copy is left out too.

---

## 5. In the compiler

- **Types**: `Property`, the ten enums (W4, W10) and the structs `Spot` and `Rgba` are built in. `Unit` and `Building` values can be `null` at run time; the checker doesn't track it, as MLOG doesn't.
- **IR**: each operation is a `mindustry` instruction named `Building.sensor`, `Unit.move`, `ubind`, …, with the receiver as first operand and the effect from the table: `sensor`, the methods written as one, `read`, `read_var`, `get_link` and a building's `radar` read the world; `lookup_item` and the like, `pack_color`, `unpack_color` and the `sensor` of content are `pure`; the rest write it (§2.2). `stop` ends its block, which is then `unreachable`. A link is `v = mindustry link("message1")`, `pure`. A sensed team id becomes a `Team` with `t = mindustry team(n)`, `pure` (W3). An exposed variable is read with `v = mindustry expose.read("job")` and written with `mindustry expose.write("job", v)` (W6), which read and write the world; a remote processor's with `Building.read_var` and `Building.write_var` on its link, with the type the remote declares (W7).
- **One table** (`semantics::catalog`) lists every operation with its parameters, result and effect, and how to write its MLOG instruction (`codegen::operations`), with the instruction's full operand list. The checker, lowering, the interpreter and code generation all read it, and the emulator reads the MLOG.
- **Code generation** writes each template with its operands. A value made by `link` is written as the block name and emits nothing, as an element reference does (CODEGEN.md G3). It is never saved on the stack, since it never changes.

### 5.1 Checking it

The world isn't simulated. The interpreter and the emulator share one **world model** (`mist_vm::world`), fed MLOG instructions: the emulator gives it the generated lines, and the interpreter builds each operation's instruction from the table with the run-time values as operands. Because both read the same table, a wrong operand order would be wrong in both: tests compare the MLOG of its operations with literal text (`crates/mist/tests/suite/world.rs`).

- Each instruction that changes the world is logged as its text with the values of its operands. A unit instruction is logged with the unit bound at that moment, so the log shows which unit acted, and shows a missing `ubind`.
- Each instruction that reads the world gives a stand-in made from its operands, so different units stay different: `ubind @poly` binds `<poly>`, a radar gives `<radar turret1>`. A number is `1`, a `bool` property `1`, an item `@copper`, a team its id, `1`, and a name `null`. Content has its real `@id` and `@name`, and its other properties are `1`; `@config` and `@currentAmmoType` are `@copper` and `@payloadType` is `@dagger`, whatever type the method expects.
- `read` and `write` on a memory block use the same memory as arrays do.

The tests compare the logs as well as what was printed. Since the two share this model, and their arithmetic, a wrong idea of the game would pass that comparison: `crates/mist-vm/tests/game.rs` holds results recorded from the game's own executor, and `crates/mist/tests/suite/game.rs` the literal output of compiled programs that once went against it.

### 5.2 In-game tests

- `read r processor2 "x"` and `write v processor2 "x"`: does a processor reach another's variables by name? Exposed variables and remotes (W6, W7) and helper processors (CALLS.md C7) rely on it, for every type W6 allows, not only numbers, and on a `write` to a name the other program doesn't use doing nothing. **Confirmed in game on build 160.**
- `ubind` on a unit value that came from `radar`: does it bind that unit? **Answered by the game's source** (§5.3): yes, if the unit is on the processor's team and logic can control its type; otherwise `@unit` becomes `null`.

### 5.3 Checked against the game's source

[`LExecutor.java`](https://github.com/Anuken/Mindustry/blob/v160.8/core/src/mindustry/logic/LExecutor.java) and [`LParser.java`](https://github.com/Anuken/Mindustry/blob/v160.8/core/src/mindustry/logic/LParser.java) (v8, build 160.8) settle these:

- **Restarting**: past the last line, or after `end`, the counter goes back to 0, and a jump past the end does the same. CODEGEN.md G8 relies on this.
- **Binding**: `ubind <type>` takes that type's units in turn. With none, or when the rules forbid unit control, `@unit` is `null`; with a unit value, it binds that unit (§5.2).
- **`within`** writes 1 or 0, but only when a unit is bound: hence `set r 0` first (§5.4). `getBlock` likewise writes nothing without a unit, and `null` for a position out of range. `ulocate` with no unit sets only `found`; the building output keeps its old value.
- **Facts of a building** (`BuildingComp.sense`): what O25 of OPTIMIZE.md senses once follows from the block, which a building keeps, or from its place, which changes only when it is carried (`BuildPayload.set`). `@itemCapacity` is overridden by cores, the containers next to them, and unit factories.
- **Numbers**: `ucontrol`, `control shoot` and `spawn` read them with `LVar.num`, where `null` is 0. The world model logs them so.
- **Sensing**: `sensor @dead` of `null` is 1; any other property of `null` is `null`. The world model gives both.
- **Printing** (`PrintI`): a number within 0.00001 of an integer prints as that integer; any other number prints as Java's `Double.toString` (`1.23456785E7`, `1.0E-4`). The interpreter (in MLOG mode) and the emulator print the same way (`mlog::value::number_text`).
- **Buffers**: `print` stops adding text at 400 characters and `draw` stops at 256 commands, silently (§6). A message block shows up to 400 characters and 24 newlines.
- **Size**: the parser reads at most 1,000 instructions and ignores the rest, silently. Labels and `#` comments don't count. A line has at most 16 tokens, and an instruction it can't read becomes a no-op without an error.
- **Locating**: `ulocate` finds at any distance and, with a unit, always sets `found`. The position is set when something is found; otherwise it may stay as it was. The building output is always written, for ore too: the building there if it is on the processor's team, or within the unit's range or the game's building range, whichever is larger; otherwise `null`. Each output therefore needs a variable of its own, even one nothing reads.
- **Content ids**: `sensor @id` gives content its `lookup` index, but **0** for content `lookup` doesn't know, such as `@air`, floors and missiles: the same as the content with index 0 (CODEGEN.md G4).
- **Objects as numbers**: where an instruction wants a number, `null` is 0 and any other object is 1. `equal` compares as objects only when both sides are.
- **`@counter`**: writing `null` or any object to it leaves the number it held, so the program goes on at the next line. A negative number starts the program over.
- **Memory**: a `read` outside a block's cells gives `null`.
- **Waiting**: `wait` ends the processor's tick and comes back to the same line until the time is up; a `wait` of 0 or less ends the tick only. Meanwhile the processor saves up at most 5 ticks' worth of instructions, which it runs at once afterwards.
- **Building control**: `control` only acts on a building linked to the processor. `set_enabled`, `aim`, `aim_unit` and `configure` on a building found by `ulocate`, `radar` or sensing do nothing.

### 5.4 As built

- **Front end**: `link` is a keyword. The checker puts the links in a scope outside every function's, as immutable `Building` bindings of kind `link`; flow analysis treats them as always assigned. A method call is a call whose callee is a field access on a `Building` or `Unit`; on a type of the program, it is a method of its own (SEMANTICS.md S26). Declaring a function named like an operation (`wait`), or a type named like a built-in one (`Pick`, `Spot`), is an error.
- **Air, floors and ores**: `@air`, `@stone`, `@ore-copper` and the others are `Block` constants too, though `lookup` doesn't know them, so a `match` on them never becomes a table (CODEGEN.md G4).
- **World processors (W10)**: the operations are entries of the same table with a flag, `world`, which the checker compares with `Analysis.world`. `sync` alone has code of its own, since its operand is a name. The world model gives two units, buildings or cores of a team for its indexes 0 and 1, two results of a `query`, and the flags as they were set. A text of the map's locale bundle might hold `{0}`, so no print after a `localeprint` becomes a `format` until the buffer is known to be empty (CODEGEN.md G10).
- **Unit types**: `@poly`, `@mono` and the other unit types are `UnitType` constants in `constants.txt`, as are the blocks (`Block`). Both match the v8 table read in game (STORAGE.md §8.1), but for `command-center`: the game keeps the retired block in the table and gives it no built-in, so it is no constant, and a `lookup` of its index is never folded into one.
- **Bools**: a `bool` sensor lowers to the instruction into a number, then `op notEqual r r 0`, so a `null` unit or building gives `false`. `within` is different: with no unit bound, MLOG leaves its result unchanged. So it is written `set r 0` then `ucontrol within x y radius r`, and its 0 or 1 is a `bool` as is. Variable naming keeps `r` apart from `x`, `y` and `radius`, which `set r 0` would otherwise overwrite before they are read. `get_block`, `get_building` and `get_floor` are the same with `set r null`: the unit can die while its block runs, as during a `wait`, and `r` may hold an earlier value.
- **`locate_building`**: `ulocate building <group> <enemy> @copper x y found result`. The ore operand is a placeholder that `building` ignores. The four outputs are `Spot`'s four fields.
- **Binding (W5)**: the checker enforces the block rules, so a unit method never emits `ubind`: its receiver is the bound unit. A `ubind` block lowers to `u = mindustry ubind(t)`, a branch on `u == null` (`Symbol("null")`, written `null`), the body, and `Unit.unbind(u)` for `release`. Code generation knows the variable that names the bound unit at the start of each block (`codegen::emit::bound`): the one that every way into the block agrees on, around loops too, unless an edge copies another value to it. A `release`, a call that binds and another value put in the variable, once nothing reads the unit any more, end it. While a unit is bound, a read of that variable reads `@unit` instead. Once the program is emitted, a `set _vN x` that no line reads is left out, repeatedly: the bind's `set u @unit`, and a unit argument a function only controls. The interpreter asserts that each unit method's receiver is the bound unit. A test removes a `ubind` from generated code and checks that the comparison fails.
- **Stand-ins** (§5.1): the emulator reads an unassigned name ending in a digit, such as `message1`, as that block, `<message1>`. Generated variables all start with `_`, so the two can't clash. A `sensor` of content is as in §5.1, and a property that type of content lacks is `null`.
- **Draw log**: a `draw triangle` whose corners are all `null` or `0` draws nothing, so it isn't logged. That covers the declarations on the first run.
- **Names**: a value made by `link` gets no `_v` variable (STORAGE.md §7). Code generation writes the block's name wherever it is used, so a recursive call can't overwrite it.
- **Conflicts (W1)**: storage selection rejects a `--memory` block that the program links, and call planning rejects a linked `--stack` block.
- **Exposed variables and remotes (W6, W7)**: `expose` and `remote` are keywords. The checker puts exposed variables beside the links, as mutable bindings of kind `expose`, and a remote as a link whose variables it records (`Analysis.exposed`, `Analysis.remotes`); flow analysis treats exposed as always assigned and never moved. A field access on a remote is that variable's type, and a place that can be assigned. Lowering turns an expose or a remote variable into a place read and written by name (`Shared`), never an SSA variable. In code generation, `expose.read` and `expose.write` are `set`s of the variable itself, and the line rewrites leave its writes in place (CODEGEN.md G10). The interpreter keeps exposed in a table of its own, and the world model the other processors' variables.
- **Warnings** (§6): `Output.warnings`, which the `mist` command prints to stderr.
  - The draw warning follows calls: a loop that calls a function that draws, directly or further down, counts as drawing, and one that calls a function that flushes counts as flushing.
  - The text count is per block and starts over at a call, so text split across blocks or printed by a callee isn't counted.

---

## 6. Target limits

**The keyed declarations** (CODEGEN.md §8) are `draw triangle`s whose corners are keyed variables. By default they sit after the program and never run (CODEGEN.md G7, STORAGE.md §8.3). With `--declare-first` they run, and from the second run on their corners would hold the previous run's values, so a `drawflush` would put real triangles on a display. So they then run on the first run only, behind `jump <past> notEqual _decl 0` and `set _decl 1`: on the first run every corner is still `null`, and the triangles have no area.

DOCS §6.4 limits buffers the compiler can't always count. Code generation reports a **warning**:

- when a loop draws without a `draw_flush` in the same loop, since the draw buffer holds 256 commands;
- when constant strings printed between two `print_flush`es in straight-line code exceed 400 characters, the text buffer's size.

Unit binding is safe by W5.

---

## 7. Summary of decisions

| #  | Topic          | Decision                                                                      |
|----|----------------|-------------------------------------------------------------------------------|
| W1 | Links          | `link name = block1;` at the top level, visible in every function, a constant `Building` |
| W2 | Operations     | Methods on `Building` and `Unit`; functions for what acts on neither, such as `get_link`, `wait`, drawing, colors and `lookup_item` |
| W3 | Sensing        | A property constant, which fixes the type, or any content, whose amount it gives; a sensed team's id becomes a `Team` |
| W4 | Radar, locate  | Built-in enums `UnitFilter`, `Pick`, `BlockGroup` and `TextAlign`, constant arguments; `Pick` is the sort and the order in one |
| W5 | Unit binding   | `ubind t as u [release] { } [else { }]`; control only on the block's `u` or a function's unit parameter; no binding inside a block |
| W6 | Exposed variables | `expose name: T;` at the top level: the processor's variable `name`, visible in every function, read again at each use; a scalar type other than an enum; not borrowed |
| W7 | Remotes        | `remote name = processor2 { x: T, … }`: a link whose variables `name.x` are read and written by name with `read` and `write` |
| W8 | Names          | MLOG's word where clear, in `snake_case`, verb first, unabbreviated; an old name is an error that gives the new one |
| W9 | Content        | `sensor` on an `Item`, `Liquid`, `UnitType`, `Block` or `Team`: its own properties, which never change; of a `Block` also what it costs |
| W10 | World processors | `processors { main: world }`; functions for what only they can do, `set_prop` and the `@client…` variables; an error without it |
